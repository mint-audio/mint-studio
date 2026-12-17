//! Provisioning of stem models, analysis models and runtime packs from local and loopback HTTP sources: verification, cancel and resume, atomic placement and named errors.
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use mint_studio_stems::provision::{pack_id, DataDirs, InstallOptions, Provisioner};
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{AnalysisTask, Asset, ModelSource, ModelState, PackSource, PackState, ProvisionErrorCode as Code, ProvisionEventKind, ProvisionStage, Provider, Sources};
use mint_studio_stems::ProvisionError;
use sha2::{Digest, Sha256};

const LIBRARY: &str = if cfg!(windows) { "onnxruntime.dll" } else if cfg!(target_os = "macos") { "libonnxruntime.dylib" } else { "libonnxruntime.so" };
const SLOW_CONSUMER: Duration = Duration::from_millis(150);
const CONSENT: InstallOptions = InstallOptions { accept_unverified_license: true };

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Weights big enough for several copy chunks, so a cancel lands mid-download.
fn weights() -> Vec<u8> {
    (0..3_500_000u32).map(|i| (i % 251) as u8).collect()
}

struct Setup {
    root: tempfile::TempDir,
    weights: Vec<u8>,
}

impl Setup {
    /// A data dir with one model plugin whose weights are only available at `<root>/source/tiny.onnx`.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let weights = weights();
        fs::create_dir_all(root.path().join("source")).unwrap();
        fs::write(root.path().join("source/tiny.onnx"), &weights).unwrap();
        let models = root.path().join("data/models");
        fs::create_dir_all(&models).unwrap();
        let json = format!(
            r#"{{ "schema_version": 1, "id": "tiny", "version": "1.0.0", "name": "Tiny", "license": {{ "spdx": "MIT", "verified": false }},
            "stems": ["voice"], "rest_derived": true, "file": {{ "name": "tiny.onnx", "sha256": "{}", "size_bytes": {} }},
            "sample_rate": 44100, "chunk_samples": 44100, "default_hop_percent": 75, "providers": ["cuda", "cpu"], "min_vram_mb": 100, "min_ram_mb": 100 }}"#,
            sha(&weights),
            weights.len()
        );
        fs::write(models.join("tiny.json"), json).unwrap();
        Self { root, weights }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn dirs(&self) -> DataDirs {
        DataDirs::under(&self.path("data"))
    }

    fn model_source(&self, url: String) -> Sources {
        Sources { models: BTreeMap::from([("tiny".to_owned(), ModelSource { url })]), ..Sources::default() }
    }

    fn local(&self) -> Provisioner {
        Provisioner::new(self.dirs(), self.model_source(self.path("source/tiny.onnx").to_string_lossy().into_owned())).unwrap()
    }

    fn part(&self) -> PathBuf {
        self.path(&format!("data/models/.downloads/{}.part", sha(&self.weights)))
    }

    /// A CPU pack as build-pack.mjs lays it out; returns its source entry.
    fn pack(&self, files: &[(&str, &[u8])]) -> PackSource {
        let dir = self.path("packs/cpu");
        fs::create_dir_all(&dir).unwrap();
        let mut list = Vec::new();
        for (name, bytes) in files {
            fs::write(dir.join(name), bytes).unwrap();
            list.push(format!(r#"{{ "name": "{name}", "sha256": "{}", "size_bytes": {} }}"#, sha(bytes), bytes.len()));
        }
        let manifest = format!(
            r#"{{ "schema_version": 1, "pack": "{}", "provider": "cpu", "os": "{}", "ort_version": "1.32.0", "files": [{}] }}"#,
            pack_id(Provider::Cpu),
            std::env::consts::OS,
            list.join(", ")
        );
        fs::write(dir.join("pack.json"), &manifest).unwrap();
        PackSource { manifest: dir.join("pack.json").to_string_lossy().into_owned(), sha256: sha(manifest.as_bytes()) }
    }

    fn with_pack(&self, source: PackSource) -> Provisioner {
        Provisioner::new(self.dirs(), Sources { runtime_packs: BTreeMap::from([(pack_id(Provider::Cpu), source)]), ..Sources::default() }).unwrap()
    }
}

fn install(p: &Provisioner, asset: &Asset, options: InstallOptions, cancel: &CancelToken) -> (Result<(), ProvisionError>, Vec<ProvisionEventKind>) {
    let mut events = Vec::new();
    let result = p.install("job", asset, options, cancel, &mut |e| {
        assert_eq!(e.job_id, "job");
        events.push(e.kind);
    });
    let terminal = events.iter().filter(|e| matches!(e, ProvisionEventKind::Done { .. } | ProvisionEventKind::Failed { .. } | ProvisionEventKind::Cancelled { .. })).count();
    assert_eq!(terminal, 1, "{events:?}");
    assert!(matches!(events.last(), Some(ProvisionEventKind::Done { .. } | ProvisionEventKind::Failed { .. } | ProvisionEventKind::Cancelled { .. })));
    (result, events)
}

fn code(result: Result<(), ProvisionError>) -> Code {
    result.unwrap_err().code
}

fn failed_code(events: &[ProvisionEventKind]) -> Option<Code> {
    events.iter().find_map(|e| match e {
        ProvisionEventKind::Failed { error_code, .. } => Some(*error_code),
        _ => None,
    })
}

fn state(p: &Provisioner) -> ModelState {
    p.status().models.into_iter().find(|m| m.model_id == "tiny").unwrap().state
}

#[test]
fn model_installs_from_a_local_source_with_monotonic_progress() {
    let s = Setup::new();
    let p = s.local();
    assert_eq!(state(&p), ModelState::Missing);
    assert_eq!(p.required("tiny").unwrap(), vec![Asset::model("tiny"), Asset::runtime_pack(&pack_id(Provider::Cpu))]);

    let (result, events) = install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default());
    result.unwrap();
    let total = s.weights.len() as u64;
    assert!(matches!(events[0], ProvisionEventKind::Started { total_bytes, resumed_bytes: 0, .. } if total_bytes == total));
    for stage in [ProvisionStage::Download, ProvisionStage::Verify] {
        let done: Vec<u64> = events.iter().filter_map(|e| match e {
            ProvisionEventKind::Progress { stage: s, done_bytes, .. } if *s == stage => Some(*done_bytes),
            _ => None,
        }).collect();
        assert!(done.windows(2).all(|w| w[0] <= w[1]), "{stage:?} {done:?}");
        assert_eq!(done.last(), Some(&total), "{stage:?}");
    }
    assert!(matches!(events.last(), Some(ProvisionEventKind::Done { already_installed: false, .. })));
    assert_eq!(fs::read(s.path("data/models/tiny.onnx")).unwrap(), s.weights);
    assert!(!s.part().exists());
    assert_eq!(state(&p), ModelState::Installed);
    assert_eq!(Provisioner::new(s.dirs(), Sources::default()).unwrap().required("tiny").unwrap(), vec![Asset::runtime_pack(&pack_id(Provider::Cpu))]);

    let (result, events) = install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default());
    result.unwrap();
    assert_eq!(events, vec![ProvisionEventKind::Done { asset: Asset::model("tiny"), already_installed: true }]);
}

#[test]
fn checksum_mismatch_deletes_the_download_and_places_nothing() {
    let s = Setup::new();
    let mut corrupt = s.weights.clone();
    corrupt[1000] ^= 0xff;
    fs::write(s.path("source/tiny.onnx"), &corrupt).unwrap();
    let p = s.local();

    let (result, events) = install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default());
    assert_eq!(code(result), Code::ChecksumMismatch);
    assert_eq!(failed_code(&events), Some(Code::ChecksumMismatch));
    assert!(!s.path("data/models/tiny.onnx").exists());
    assert!(!s.part().exists(), "a corrupt download must not be resumed");
    assert_eq!(state(&p), ModelState::Missing);
}

#[test]
fn cancel_keeps_the_partial_download_and_the_next_install_resumes_it() {
    let s = Setup::new();
    let p = s.local();
    let cancel = CancelToken::default();
    let mut events = Vec::new();
    let result = p.install("job", &Asset::model("tiny"), CONSENT, &cancel, &mut |e| {
        // A slow consumer lets the throttle pass a mid-download event.
        thread::sleep(SLOW_CONSUMER);
        if matches!(e.kind, ProvisionEventKind::Progress { done_bytes, .. } if done_bytes > 0) {
            cancel.cancel();
        }
        events.push(e.kind);
    });
    assert_eq!(code(result), Code::Cancelled);
    assert!(matches!(events.last(), Some(ProvisionEventKind::Cancelled { .. })), "{events:?}");
    assert!(failed_code(&events).is_none());
    assert!(!s.path("data/models/tiny.onnx").exists());
    let kept = fs::metadata(s.part()).unwrap().len();
    assert!(kept > 0 && kept < s.weights.len() as u64, "kept {kept}");
    assert_eq!(state(&p), ModelState::Partial);

    let (result, events) = install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default());
    result.unwrap();
    assert!(matches!(events[0], ProvisionEventKind::Started { resumed_bytes, .. } if resumed_bytes == kept));
    assert_eq!(fs::read(s.path("data/models/tiny.onnx")).unwrap(), s.weights);

    fs::write(s.part(), b"leftover").unwrap();
    p.discard(&Asset::model("tiny")).unwrap();
    assert!(!s.part().exists());
}

#[test]
fn unverified_license_needs_consent_and_missing_sources_are_named() {
    let s = Setup::new();
    let p = s.local();
    let (result, events) = install(&p, &Asset::model("tiny"), InstallOptions::default(), &CancelToken::default());
    assert_eq!(code(result), Code::LicenseUnverified);
    assert_eq!(failed_code(&events), Some(Code::LicenseUnverified));
    assert!(!s.part().exists());

    let unsourced = Provisioner::new(s.dirs(), Sources::default()).unwrap();
    assert!(!unsourced.status().models.iter().find(|m| m.model_id == "tiny").unwrap().source_configured);
    assert_eq!(code(install(&unsourced, &Asset::model("tiny"), CONSENT, &CancelToken::default()).0), Code::SourceMissing);
    assert_eq!(code(install(&unsourced, &Asset::runtime_pack(&pack_id(Provider::Cpu)), CONSENT, &CancelToken::default()).0), Code::SourceMissing);
}

#[test]
fn weights_copied_in_by_hand_are_verified_without_downloading() {
    let s = Setup::new();
    fs::write(s.path("data/models/tiny.onnx"), &s.weights).unwrap();
    let p = Provisioner::new(s.dirs(), Sources::default()).unwrap();
    assert_eq!(state(&p), ModelState::Unchecked);
    install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default()).0.unwrap();
    assert_eq!(state(&p), ModelState::Installed);
}

/// Serves `body` at any path over HTTP/1.1, honouring `Range: bytes=N-`; records each request's Range header.
fn serve(body: Vec<u8>) -> (String, Arc<Mutex<Vec<Option<String>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/tiny.onnx", listener.local_addr().unwrap().port());
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let seen = ranges.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut range = None;
            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                    range = Some(value.trim_end_matches('-').to_owned());
                }
            }
            seen.lock().unwrap().push(range.clone());
            let from = range.as_deref().map_or(0, |r| r.parse::<usize>().unwrap());
            let status = if from > 0 { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}", body.len() - 1, body.len()) } else { "200 OK".to_owned() };
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len() - from);
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body[from..]).unwrap();
        }
    });
    (url, ranges)
}

#[test]
fn http_download_resumes_from_the_partial_file() {
    let s = Setup::new();
    let (url, ranges) = serve(s.weights.clone());
    let half = s.weights.len() / 2;
    fs::create_dir_all(s.part().parent().unwrap()).unwrap();
    fs::write(s.part(), &s.weights[..half]).unwrap();
    let p = Provisioner::new(s.dirs(), s.model_source(url)).unwrap();

    let (result, events) = install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default());
    result.unwrap();
    assert!(matches!(events[0], ProvisionEventKind::Started { resumed_bytes, .. } if resumed_bytes == half as u64));
    assert_eq!(*ranges.lock().unwrap(), vec![Some(half.to_string())]);
    assert_eq!(fs::read(s.path("data/models/tiny.onnx")).unwrap(), s.weights);
}

#[test]
fn offline_source_fails_as_unreachable() {
    let s = Setup::new();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let p = Provisioner::new(s.dirs(), s.model_source(format!("http://127.0.0.1:{port}/tiny.onnx"))).unwrap();
    let (result, events) = install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default());
    assert_eq!(code(result), Code::SourceUnreachable);
    assert_eq!(failed_code(&events), Some(Code::SourceUnreachable));
    assert!(!s.path("data/models/tiny.onnx").exists());
}

#[test]
fn runtime_pack_installs_atomically_and_reinstall_is_a_no_op() {
    let s = Setup::new();
    let p = s.with_pack(s.pack(&[(LIBRARY, b"library v1"), ("LICENSE", b"MIT"), ("NOTICE", b"MIT")]));
    let id = pack_id(Provider::Cpu);
    let cpu = |p: &Provisioner| p.status().runtime_packs.into_iter().find(|x| x.pack_id == id).unwrap();
    assert_eq!(cpu(&p).state, PackState::Missing);
    assert!(cpu(&p).source_configured);

    let (result, events) = install(&p, &Asset::runtime_pack(&id), CONSENT, &CancelToken::default());
    result.unwrap();
    assert!(matches!(events.last(), Some(ProvisionEventKind::Done { already_installed: false, .. })));
    let placed = s.path("data/runtime/cpu");
    assert_eq!(fs::read(placed.join(LIBRARY)).unwrap(), b"library v1");
    assert_eq!(fs::read(placed.join("NOTICE")).unwrap(), b"MIT");
    assert_eq!(fs::read(placed.join("pack.json")).unwrap(), fs::read(s.path("packs/cpu/pack.json")).unwrap());
    assert_eq!(cpu(&p).state, PackState::Installed);
    assert_eq!(cpu(&p).ort_version.as_deref(), Some("1.32.0"));
    assert!(!s.path(&format!("data/runtime/.downloads/{id}")).exists());

    let (result, events) = install(&p, &Asset::runtime_pack(&id), CONSENT, &CancelToken::default());
    result.unwrap();
    assert!(matches!(events.last(), Some(ProvisionEventKind::Done { already_installed: true, .. })));

    // An update replaces the whole directory; files dropped from the pack go with it.
    let p = s.with_pack(s.pack(&[(LIBRARY, b"library v2"), ("LICENSE", b"MIT")]));
    fs::remove_file(s.path("packs/cpu/NOTICE")).unwrap();
    install(&p, &Asset::runtime_pack(&id), CONSENT, &CancelToken::default()).0.unwrap();
    assert_eq!(fs::read(placed.join(LIBRARY)).unwrap(), b"library v2");
    assert!(!placed.join("NOTICE").exists());
}

#[test]
fn tampered_or_unsafe_pack_manifests_are_rejected_before_anything_is_placed() {
    let s = Setup::new();
    let id = pack_id(Provider::Cpu);
    let mut source = s.pack(&[(LIBRARY, b"library")]);
    source.sha256 = sha(b"some other manifest");
    let (result, events) = install(&s.with_pack(source), &Asset::runtime_pack(&id), CONSENT, &CancelToken::default());
    assert_eq!(code(result), Code::ChecksumMismatch);
    assert_eq!(failed_code(&events), Some(Code::ChecksumMismatch));

    let source = s.pack(&[(LIBRARY, b"library"), ("../escape", b"escape")]);
    assert_eq!(code(install(&s.with_pack(source), &Asset::runtime_pack(&id), CONSENT, &CancelToken::default()).0), Code::ManifestInvalid);

    let source = s.pack(&[("LICENSE", b"no library")]);
    assert_eq!(code(install(&s.with_pack(source), &Asset::runtime_pack(&id), CONSENT, &CancelToken::default()).0), Code::ManifestInvalid);

    let mut source = s.pack(&[(LIBRARY, b"library")]);
    fs::write(s.path(&format!("packs/cpu/{LIBRARY}")), b"tampered").unwrap();
    source.sha256 = sha(&fs::read(s.path("packs/cpu/pack.json")).unwrap());
    assert_eq!(code(install(&s.with_pack(source), &Asset::runtime_pack(&id), CONSENT, &CancelToken::default()).0), Code::ChecksumMismatch);
    assert!(!s.path("data/runtime/cpu").exists());
}

#[test]
fn a_pack_for_another_os_is_refused() {
    let s = Setup::new();
    let other = if cfg!(windows) { "cpu-linux" } else { "cpu-windows" };
    let p = Provisioner::new(s.dirs(), Sources { runtime_packs: BTreeMap::from([(other.to_owned(), s.pack(&[(LIBRARY, b"x")]))]), ..Sources::default() }).unwrap();
    assert_eq!(code(install(&p, &Asset::runtime_pack(other), CONSENT, &CancelToken::default()).0), Code::ManifestInvalid);
}

#[test]
fn sources_files_are_validated() {
    let s = Setup::new();
    let path = s.path("sources.json");
    fs::write(&path, r#"{ "schema_version": 1, "models": { "tiny": { "url": "http://example.org/tiny.onnx" } } }"#).unwrap();
    assert_eq!(mint_studio_stems::provision::read_sources(&path).unwrap_err().code, Code::ManifestInvalid);
    fs::write(&path, format!(r#"{{ "schema_version": 1, "models": {{ "tiny": {{ "url": "{}" }} }} }}"#, Path::new("relative/tiny.onnx").display())).unwrap();
    assert_eq!(mint_studio_stems::provision::read_sources(&path).unwrap_err().code, Code::ManifestInvalid);
    fs::write(&path, r#"{ "schema_version": 1, "models": { "tiny": { "url": "https://example.org/tiny.onnx" } } }"#).unwrap();
    assert_eq!(mint_studio_stems::provision::read_sources(&path).unwrap().models["tiny"].url, "https://example.org/tiny.onnx");
    fs::write(&path, r#"{ "schema_version": 1, "analysis_models": { "tiny-beats": { "url": "http://example.org/beats.onnx" } } }"#).unwrap();
    assert_eq!(mint_studio_stems::provision::read_sources(&path).unwrap_err().code, Code::ManifestInvalid);
}

/// An analysis model plugin in `<models>/analysis/` whose weights are only available at `<root>/source/beats.onnx`.
fn analysis_plugin(s: &Setup, verified: bool) -> Vec<u8> {
    let weights: Vec<u8> = (0..1_500_000u32).map(|i| (i % 241) as u8).collect();
    fs::write(s.path("source/beats.onnx"), &weights).unwrap();
    let dir = s.path("data/models/analysis");
    fs::create_dir_all(&dir).unwrap();
    let json = format!(
        r#"{{ "schema_version": 1, "id": "tiny-beats", "version": "1.0.0", "name": "Tiny beats", "task": "beats", "license": {{ "spdx": "MIT", "verified": {verified} }},
        "file": {{ "name": "tiny-beats.onnx", "sha256": "{}", "size_bytes": {} }}, "providers": ["cpu"], "upstream": "generated test weights" }}"#,
        sha(&weights),
        weights.len()
    );
    fs::write(dir.join("tiny-beats.json"), json).unwrap();
    weights
}

fn analysis_sources(s: &Setup) -> Sources {
    Sources { analysis_models: BTreeMap::from([("tiny-beats".to_owned(), ModelSource { url: s.path("source/beats.onnx").to_string_lossy().into_owned() })]), ..Sources::default() }
}

#[test]
fn analysis_models_install_like_weights_and_report_their_status() {
    let s = Setup::new();
    let weights = analysis_plugin(&s, true);
    let p = Provisioner::new(s.dirs(), analysis_sources(&s)).unwrap();
    let asset = Asset::analysis_model("tiny-beats");
    let status = |p: &Provisioner| p.status().analysis_models.into_iter().find(|m| m.model_id == "tiny-beats").unwrap();
    assert_eq!(status(&p).state, ModelState::Missing);
    assert_eq!(status(&p).task, AnalysisTask::Beats);
    assert!(status(&p).source_configured);
    let built_in: Vec<String> = p.status().analysis_models.into_iter().map(|m| m.model_id).collect();
    assert!(built_in.contains(&"beat-this-small0".to_owned()) && built_in.contains(&"keycnn".to_owned()), "{built_in:?}");
    assert!(p.required_analysis().contains(&asset));

    let (result, events) = install(&p, &asset, InstallOptions::default(), &CancelToken::default());
    result.unwrap();
    assert!(matches!(&events[0], ProvisionEventKind::Started { asset: a, total_bytes, resumed_bytes: 0 } if *a == asset && *total_bytes == weights.len() as u64));
    assert!(events.iter().any(|e| matches!(e, ProvisionEventKind::Progress { stage: ProvisionStage::Verify, done_bytes, .. } if *done_bytes == weights.len() as u64)));
    assert!(matches!(events.last(), Some(ProvisionEventKind::Done { already_installed: false, .. })));
    assert_eq!(fs::read(s.path("data/models/tiny-beats.onnx")).unwrap(), weights);
    assert_eq!(status(&p).state, ModelState::Installed);
    assert_eq!(status(&p).downloaded_bytes, weights.len() as u64);
    assert!(!p.required_analysis().contains(&asset));
    assert_eq!(p.registry().verify_analysis("tiny-beats").unwrap(), s.path("data/models/tiny-beats.onnx"));

    let (result, events) = install(&p, &asset, InstallOptions::default(), &CancelToken::default());
    result.unwrap();
    assert_eq!(events, vec![ProvisionEventKind::Done { asset: asset.clone(), already_installed: true }]);
}

#[test]
fn analysis_models_need_consent_a_source_and_matching_weights() {
    let s = Setup::new();
    let weights = analysis_plugin(&s, false);
    let asset = Asset::analysis_model("tiny-beats");
    let p = Provisioner::new(s.dirs(), analysis_sources(&s)).unwrap();
    assert_eq!(code(install(&p, &asset, InstallOptions::default(), &CancelToken::default()).0), Code::LicenseUnverified);

    let unsourced = Provisioner::new(s.dirs(), Sources::default()).unwrap();
    assert!(!unsourced.status().analysis_models.iter().find(|m| m.model_id == "tiny-beats").unwrap().source_configured);
    assert_eq!(code(install(&unsourced, &asset, CONSENT, &CancelToken::default()).0), Code::SourceMissing);
    assert_eq!(code(install(&unsourced, &Asset::analysis_model("no-such-model"), CONSENT, &CancelToken::default()).0), Code::SourceMissing);

    let mut corrupt = weights.clone();
    corrupt[10] ^= 0xff;
    fs::write(s.path("source/beats.onnx"), &corrupt).unwrap();
    let (result, events) = install(&p, &asset, CONSENT, &CancelToken::default());
    assert_eq!(code(result), Code::ChecksumMismatch);
    assert_eq!(failed_code(&events), Some(Code::ChecksumMismatch));
    assert!(!s.path("data/models/tiny-beats.onnx").exists());
    assert!(p.registry().verify_analysis("tiny-beats").is_err());

    let part = s.path(&format!("data/models/.downloads/{}.part", sha(&weights)));
    fs::write(&part, b"leftover").unwrap();
    assert_eq!(p.status().analysis_models.iter().find(|m| m.model_id == "tiny-beats").unwrap().state, ModelState::Partial);
    p.discard(&asset).unwrap();
    assert!(!part.exists());
}

#[test]
fn an_analysis_model_may_not_reuse_a_weights_file_name_with_other_weights() {
    let s = Setup::new();
    analysis_plugin(&s, true);
    let path = s.path("data/models/analysis/tiny-beats.json");
    fs::write(&path, fs::read_to_string(&path).unwrap().replace("tiny-beats.onnx", "tiny.onnx")).unwrap();
    assert_eq!(Provisioner::new(s.dirs(), Sources::default()).err().map(|e| e.code), Some(Code::ManifestInvalid));
}
