//! Provisioning of stem models, analysis models and runtime packs from local and loopback HTTP sources: verification, cancel and resume, atomic placement and named errors.
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use mint_studio_stems::device::{cpu_device, Device};
use mint_studio_stems::policy::os_order;
use mint_studio_stems::provision::{pack_id, DataDirs, InstallOptions, PlanRequest, Provisioner, DEFAULT_MODEL};
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{
    AnalysisTask, Asset, BenchFile, BenchResult, BenchStatus, ConsentFile, ErrorCode, ModelSource, ModelState, PackSource, PackState, ProvisionErrorCode as Code, ProvisionEventKind,
    ProvisionStage, Provider, Sources, StepState,
};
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
fn status_summary_says_what_is_missing_and_what_to_do() {
    let s = Setup::new();
    let summary = Provisioner::new(s.dirs(), Sources::default()).unwrap().status().summary();
    assert!(summary.starts_with("No stem model installed. Decks play the full mix. Run `mint stems setup` to install "), "{summary}");
    assert!(summary.contains("No ONNX Runtime pack installed, and none is published for"), "{summary}");

    let p = s.local();
    install(&p, &Asset::model("tiny"), CONSENT, &CancelToken::default()).0.unwrap();
    let summary = s.with_pack(s.pack(&[])).status().summary();
    assert!(summary.contains("Stem model installed: ") && summary.contains("Tiny"), "{summary}");
    assert!(summary.contains("No ONNX Runtime pack installed; `mint stems setup` installs one."), "{summary}");
}

#[test]
fn a_split_without_weights_says_the_model_is_not_installed() {
    let s = Setup::new();
    let registry = mint_studio_stems::registry::Registry::open(&s.path("data/models")).unwrap();
    let error = registry.verify("tiny").unwrap_err();
    assert_eq!(error.code, mint_studio_stems::types::ErrorCode::ModelMissing);
    assert_eq!(error.message, "Tiny is not installed; run `mint stems setup` to install it");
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

// ---- app setup: sources, plan, consent, manual drop ----

#[test]
fn effective_sources_merge_the_user_file_over_the_pinned_defaults() {
    let s = Setup::new();
    let defaults = Sources::effective(None).unwrap();
    let p = Provisioner::new(s.dirs(), defaults).unwrap();
    let status = p.status();
    let htdemucs = status.models.iter().find(|m| m.model_id == DEFAULT_MODEL).unwrap();
    assert!(htdemucs.source_configured, "the built-in weights are pinned to a public revision");
    assert!(status.analysis_models.iter().filter(|m| m.model_id != "tiny-beats").all(|m| !m.source_configured), "analysis models have no default location");
    assert!(status.runtime_packs.iter().all(|r| !r.source_configured), "runtime packs have no default location");

    let pack = s.pack(&[(LIBRARY, b"runtime")]);
    let user = s.path("sources.json");
    let mirror = s.path("mirror/htdemucs.onnx").to_string_lossy().into_owned();
    let text = serde_json::json!({ "schema_version": 1, "models": { "tiny": { "url": mirror } }, "runtime_packs": { pack_id(Provider::Cpu): { "manifest": pack.manifest, "sha256": pack.sha256 } } });
    fs::write(&user, text.to_string()).unwrap();
    let merged = Sources::effective(Some(&user)).unwrap();
    assert_eq!(merged.models["tiny"].url, mirror);
    assert_eq!(merged.runtime_packs[&pack_id(Provider::Cpu)], pack);
    let p = Provisioner::new(s.dirs(), merged).unwrap();
    assert!(p.status().runtime_packs.iter().find(|r| r.provider == Provider::Cpu).unwrap().source_configured);
    assert!(p.status().models.iter().find(|m| m.model_id == DEFAULT_MODEL).unwrap().source_configured, "defaults survive for other ids");

    fs::write(&user, r#"{ "schema_version": 1, "runtime_packs": { "cpu-linux": { "manifest": "/p/pack.json", "sha256": "latest" } } }"#).unwrap();
    assert_eq!(Sources::effective(Some(&user)).unwrap_err().code, Code::ManifestInvalid, "an unpinned pack is refused");
}

/// The tiny model allowed on every provider, so the first GPU provider of this OS is a candidate.
fn any_provider(s: &Setup) {
    let path = s.path("data/models/tiny.json");
    fs::write(&path, fs::read_to_string(&path).unwrap().replace(r#""providers": ["cuda", "cpu"]"#, r#""providers": ["cuda", "directml", "coreml", "cpu"]"#)).unwrap();
}

fn first_gpu() -> Provider {
    os_order()[0]
}

fn gpu_device(name: &str, vram_mb: u64, integrated: bool) -> Device {
    Device { provider: first_gpu(), index: 0, name: name.into(), driver_version: "551.23".into(), vram_total_mb: Some(vram_mb), vram_free_mb: Some(vram_mb), integrated }
}

/// A machine with exactly `gpus` for the first GPU provider of this OS, and a CPU.
fn machine(p: Provisioner, gpus: Vec<Device>) -> Provisioner {
    p.with_devices(move |provider| match provider {
        Provider::Cpu => vec![cpu_device()],
        p if p == first_gpu() => gpus.clone(),
        _ => Vec::new(),
    })
}

fn bench_result(device: &Device, status: BenchStatus, sha256: &str, rtf: Option<f64>) -> BenchResult {
    BenchResult {
        provider: device.provider,
        device: device.bench_device(),
        ort_version: "1.32.0".into(),
        model_id: "tiny".into(),
        model_sha256: sha256.into(),
        status,
        error_code: (status != BenchStatus::Ok).then_some(ErrorCode::ProviderCrashed),
        reason: (status != BenchStatus::Ok).then(|| "driver reset".into()),
        timeout_seconds: 120,
        first_chunk_seconds: rtf.map(|_| 1.0),
        steady_chunk_seconds: rtf.map(|_| 0.5),
        projected_rtf: rtf,
        peak_vram_mb: None,
        blacklisted: (status != BenchStatus::Ok).then_some(true),
        measured_at: "2026-12-17T10:00:00Z".into(),
    }
}

fn write_bench(s: &Setup, results: Vec<BenchResult>) {
    fs::create_dir_all(s.path("data/cache")).unwrap();
    fs::write(s.path("data/cache/bench.json"), serde_json::to_string(&BenchFile { schema_version: 1, results }).unwrap()).unwrap();
}

#[test]
fn plan_picks_a_discrete_gpu_with_enough_vram_else_the_cpu_and_says_why() {
    let s = Setup::new();
    any_provider(&s);
    let request = PlanRequest { model_id: Some("tiny"), analysis: false };
    let plan = |gpus: Vec<Device>| machine(s.local(), gpus).plan(&request).unwrap();

    // A GPU the model fits on is not expected without a runtime pack for it: none installed and no source configured.
    let packless = plan(vec![gpu_device("Test RTX", 12288, false)]);
    assert_eq!(packless.expected.provider, Provider::Cpu);
    assert!(packless.reason.starts_with("No ") && packless.reason.ends_with(" runtime pack is available; Tiny runs on the CPU."), "{}", packless.reason);
    assert!(packless.steps.iter().all(|step| step.asset != Asset::runtime_pack(&pack_id(first_gpu()))), "and the plan installs none");

    // With a source for the GPU pack, its install is a step and the GPU is expected.
    let gpu_pack = PackSource { manifest: s.path("packs/gpu/pack.json").to_string_lossy().into_owned(), sha256: "0".repeat(64) };
    let mut sources = s.model_source(s.path("source/tiny.onnx").to_string_lossy().into_owned());
    sources.runtime_packs.insert(pack_id(first_gpu()), gpu_pack);
    let sourced = machine(Provisioner::new(s.dirs(), sources).unwrap(), vec![gpu_device("Test RTX", 12288, false)]).plan(&request).unwrap();
    assert_eq!(sourced.expected.provider, first_gpu());
    assert!(sourced.steps.iter().any(|step| step.asset == Asset::runtime_pack(&pack_id(first_gpu()))));

    // A pack placed by hand counts as installed.
    fs::create_dir_all(s.path("data/runtime").join(first_gpu().as_str())).unwrap();
    fs::write(s.path("data/runtime").join(first_gpu().as_str()).join(LIBRARY), b"runtime").unwrap();
    let ready = plan(vec![gpu_device("Test RTX", 12288, false)]);
    assert_eq!((ready.expected.provider, ready.expected.device.as_str()), (first_gpu(), "Test RTX"));
    assert!(ready.benchmark_needed && ready.expected.projected_rtf.is_none());

    let integrated = plan(vec![gpu_device("Test 760M", 512, true)]);
    assert_eq!(integrated.expected.provider, Provider::Cpu);
    assert_eq!(integrated.reason, "Test 760M is integrated; Tiny runs on the CPU.");

    let small = plan(vec![gpu_device("Test 2GB", 64, false)]);
    assert_eq!(small.expected.provider, Provider::Cpu);
    assert!(small.reason.contains("64 MB VRAM") && small.reason.contains("needs 100 MB"), "{}", small.reason);

    let none = plan(Vec::new());
    assert_eq!((none.expected.provider, none.expected.device.clone()), (Provider::Cpu, cpu_device().name));
    assert!(none.reason.starts_with("No discrete GPU"), "{}", none.reason);

    // A device blacklisted for these weights and this driver is passed over; a new driver makes it eligible again.
    let gpu = gpu_device("Test RTX", 12288, false);
    write_bench(&s, vec![bench_result(&gpu, BenchStatus::Crashed, &sha(&s.weights), None)]);
    let blacklisted = plan(vec![gpu.clone()]);
    assert_eq!(blacklisted.expected.provider, Provider::Cpu);
    assert_eq!(blacklisted.reason, "Test RTX failed its benchmark (provider_crashed); Tiny runs on the CPU.");
    let updated = plan(vec![Device { driver_version: "560.1".into(), ..gpu }]);
    assert_eq!(updated.expected.provider, first_gpu());
}

#[test]
fn plan_uses_a_current_benchmark_for_the_projection() {
    let s = Setup::new();
    let installed = s.pack(&[(LIBRARY, b"runtime")]);
    install(&s.with_pack(installed), &Asset::runtime_pack(&pack_id(Provider::Cpu)), InstallOptions::default(), &CancelToken::default()).0.unwrap();
    let cpu = cpu_device();
    let request = PlanRequest { model_id: Some("tiny"), analysis: false };
    let p = machine(s.local(), Vec::new());

    write_bench(&s, vec![bench_result(&cpu, BenchStatus::Ok, "0000000000000000000000000000000000000000000000000000000000000000", Some(2.0))]);
    assert!(p.plan(&request).unwrap().benchmark_needed, "a result for other weights is not current");

    write_bench(&s, vec![bench_result(&cpu, BenchStatus::Ok, &sha(&s.weights), Some(2.0))]);
    let plan = p.plan(&request).unwrap();
    assert_eq!(plan.expected.projected_rtf, Some(2.0));
    assert!(!plan.benchmark_needed);
}

#[test]
fn plan_steps_follow_required_and_are_ready_after_consent_or_blocked_without_a_source() {
    let s = Setup::new();
    analysis_plugin(&s, false);
    let cpu_pack = Asset::runtime_pack(&pack_id(Provider::Cpu));
    let request = PlanRequest { model_id: Some("tiny"), analysis: true };

    let unsourced = machine(Provisioner::new(s.dirs(), Sources::default()).unwrap(), Vec::new()).plan(&request).unwrap();
    let assets: Vec<&Asset> = unsourced.steps.iter().map(|step| &step.asset).collect();
    assert_eq!(assets, [&Asset::model("tiny"), &cpu_pack, &Asset::analysis_model("beat-this-small0"), &Asset::analysis_model("keycnn"), &Asset::analysis_model("tiny-beats")], "the CPU pack is listed once");
    assert!(unsourced.steps.iter().all(|step| step.state == StepState::Blocked && step.blocked_code == Some(Code::SourceMissing)));
    assert_eq!(unsourced.download_bytes, 0, "blocked steps download nothing");
    assert!(unsourced.steps[0].license.is_some(), "a blocked step still shows the licence it will need for a manual drop");
    assert_eq!(unsourced.steps[0].blocked_reason.as_deref(), Some("No download source is configured for Tiny; choose a sources file or the weights file."));
    assert_eq!(
        unsourced.steps[1].blocked_reason,
        Some(format!("No download is published for the CPU runtime pack ({}) yet; choose a sources file or a runtime pack folder.", pack_id(Provider::Cpu))),
        "a blocked step says plainly what is unavailable"
    );

    let mut sources = analysis_sources(&s);
    sources.models.insert("tiny".into(), ModelSource { url: s.path("source/tiny.onnx").to_string_lossy().into_owned() });
    let p = machine(Provisioner::new(s.dirs(), sources).unwrap(), Vec::new());
    let plan = p.plan(&request).unwrap();
    assert_eq!(plan.steps[0].state, StepState::NeedsConsent);
    assert_eq!(plan.steps[0].remaining_bytes, s.weights.len() as u64);
    assert_eq!(plan.steps[0].license.as_ref().unwrap().spdx, "MIT");
    assert_eq!(plan.steps[0].blocked_reason, None, "only blocked steps carry a reason");
    let tiny_beats = plan.steps.iter().find(|step| step.asset == Asset::analysis_model("tiny-beats")).unwrap();
    assert_eq!(tiny_beats.state, StepState::NeedsConsent);
    assert_eq!(plan.download_bytes, s.weights.len() as u64 + 1_500_000);

    // Consent is bound to the weights: recorded, the step is ready and install needs no flag.
    assert!(p.consent(&Asset::model("tiny")).unwrap().is_empty());
    let recorded = p.record_consent(&Asset::model("tiny")).unwrap();
    assert_eq!((recorded.len(), recorded[0].sha256.as_str()), (1, sha(&s.weights).as_str()));
    let stored: ConsentFile = serde_json::from_str(&fs::read_to_string(s.path("data/consent.json")).unwrap()).unwrap();
    assert_eq!(stored.licenses, recorded);
    assert_eq!(p.consent(&Asset::model("tiny")).unwrap(), recorded);
    assert_eq!(p.plan(&request).unwrap().steps[0].state, StepState::Ready);
    install(&p, &Asset::model("tiny"), InstallOptions::default(), &CancelToken::default()).0.unwrap();
    assert_eq!(state(&p), ModelState::Installed);
    let plan = p.plan(&request).unwrap();
    assert_eq!(plan.steps[0].asset, cpu_pack, "installed weights leave the plan");

    // New weights under the same id ask again.
    let path = s.path("data/models/tiny.json");
    fs::write(&path, fs::read_to_string(&path).unwrap().replace(&sha(&s.weights), &"a".repeat(64))).unwrap();
    let changed = machine(Provisioner::new(s.dirs(), Sources::default()).unwrap(), Vec::new());
    assert!(changed.consent(&Asset::model("tiny")).unwrap().is_empty());
    assert_eq!(code(install(&changed, &Asset::model("tiny"), InstallOptions::default(), &CancelToken::default()).0), Code::LicenseUnverified);
}

#[test]
fn a_hand_picked_weights_file_is_checked_against_the_pinned_hash() {
    let s = Setup::new();
    let p = Provisioner::new(s.dirs(), Sources::default()).unwrap();
    let asset = Asset::model("tiny");
    let import = |path: &Path| {
        let mut events = Vec::new();
        let result = p.import_file("job", &asset, path, &CancelToken::default(), &mut |e| events.push(e.kind));
        (result, events)
    };
    assert_eq!(code(import(&s.path("source/tiny.onnx")).0), Code::LicenseUnverified, "a manual drop needs the stored consent too");
    p.record_consent(&asset).unwrap();

    let mut corrupt = s.weights.clone();
    corrupt[7] ^= 0xff;
    fs::write(s.path("corrupt.onnx"), &corrupt).unwrap();
    let (result, events) = import(&s.path("corrupt.onnx"));
    assert_eq!(code(result), Code::ChecksumMismatch);
    assert_eq!(failed_code(&events), Some(Code::ChecksumMismatch));
    fs::write(s.path("short.onnx"), &s.weights[..1000]).unwrap();
    assert_eq!(code(import(&s.path("short.onnx")).0), Code::ChecksumMismatch);
    assert!(!s.path("data/models/tiny.onnx").exists(), "a mismatch places nothing");
    assert_eq!(fs::read_dir(s.path("data/models/.downloads")).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "import")).count(), 0);

    let (result, events) = import(&s.path("source/tiny.onnx"));
    result.unwrap();
    assert!(events.iter().all(|e| !matches!(e, ProvisionEventKind::Progress { stage: ProvisionStage::Download, .. })), "verify only");
    assert!(events.iter().any(|e| matches!(e, ProvisionEventKind::Progress { stage: ProvisionStage::Verify, done_bytes, .. } if *done_bytes == s.weights.len() as u64)));
    assert_eq!(fs::read(s.path("data/models/tiny.onnx")).unwrap(), s.weights);
    assert_eq!(state(&p), ModelState::Installed, "verified once, remembered");
    assert!(fs::metadata(s.path("source/tiny.onnx")).is_ok(), "the user's file stays where it was");
}

#[test]
fn a_hand_picked_pack_folder_needs_its_manifest_hash_confirmed() {
    let s = Setup::new();
    let p = Provisioner::new(s.dirs(), Sources::default()).unwrap();
    let source = s.pack(&[(LIBRARY, b"runtime library"), ("provider.so", b"provider")]);
    let dir = s.path("packs/cpu");
    let id = pack_id(Provider::Cpu);
    let import = |confirmed: Option<&str>| {
        let mut events = Vec::new();
        let result = p.import_pack("job", &id, &dir, confirmed, &CancelToken::default(), &mut |e| events.push(e.kind));
        (result, events)
    };
    let pack_state = || p.status().runtime_packs.into_iter().find(|r| r.provider == Provider::Cpu).unwrap().state;

    let (manifest, hash) = p.read_pack(&id, &dir).unwrap();
    assert_eq!((hash.as_str(), manifest.files.len()), (source.sha256.as_str(), 2));
    let (result, events) = import(None);
    assert_eq!(code(result), Code::PackUnconfirmed);
    assert_eq!(failed_code(&events), Some(Code::PackUnconfirmed));
    assert_eq!(code(import(Some(&"0".repeat(64))).0), Code::PackUnconfirmed);
    assert_eq!(pack_state(), PackState::Missing);

    fs::write(dir.join("provider.so"), b"tampered!").unwrap();
    assert_eq!(code(import(Some(&hash)).0), Code::ChecksumMismatch);
    fs::write(dir.join("provider.so"), b"providex").unwrap();
    assert_eq!(code(import(Some(&hash)).0), Code::ChecksumMismatch, "same size, other bytes");
    assert_eq!(pack_state(), PackState::Missing, "nothing placed");

    fs::write(dir.join("provider.so"), b"provider").unwrap();
    let (result, events) = import(Some(&hash));
    result.unwrap();
    assert!(events.iter().all(|e| !matches!(e, ProvisionEventKind::Progress { stage: ProvisionStage::Download, .. })), "verify only");
    assert!(matches!(events.last(), Some(ProvisionEventKind::Done { already_installed: false, .. })));
    assert_eq!(pack_state(), PackState::Installed);
    assert_eq!(fs::read(s.path(&format!("data/runtime/cpu/{LIBRARY}"))).unwrap(), b"runtime library");
    let stored: ConsentFile = serde_json::from_str(&fs::read_to_string(s.path("data/consent.json")).unwrap()).unwrap();
    assert_eq!((stored.local_packs[0].pack_id.as_str(), stored.local_packs[0].manifest_sha256.as_str()), (id.as_str(), hash.as_str()));
    assert!(matches!(import(Some(&hash)).1.last(), Some(ProvisionEventKind::Done { already_installed: true, .. })));

    let other_os = if cfg!(windows) { "cpu-linux" } else { "cpu-windows" };
    assert_eq!(p.read_pack(other_os, &dir).unwrap_err().code, Code::ManifestInvalid);
    let mut events = Vec::new();
    assert_eq!(p.import_pack("job", other_os, &dir, Some(&hash), &CancelToken::default(), &mut |e| events.push(e.kind)).unwrap_err().code, Code::ManifestInvalid);
}
