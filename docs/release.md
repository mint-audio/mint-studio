# Releasing Mint Studio

Two workflows: `.github/workflows/ci.yml` (every push to `main` and every pull request) and `.github/workflows/release.yml` (manual or tag). Nothing is published, signed or notarized without the secrets and the decision below. A release is only ever created as a **draft**.

## CI (`ci.yml`)

One job on `ubuntu-latest`, `windows-latest` and `macos-latest`, no secrets, read-only token:

1. `npm run agents:check`, `npm run contracts`, `node scripts/validate-mappings.mjs`.
2. `node --test "packaging/**/*.test.mjs"` (the runtime-pack builder).
3. `cargo test --workspace --locked` (Linux first installs `libasound2-dev` and `libudev-dev`, for the audio and MIDI crates).
4. `npm test` in `packages/plugin-sdk`; `npm run typecheck` and `npm test` in `apps/studio` (the theme and UI packages are tested there).
5. `npm run tauri -- build --debug --no-bundle` in `apps/studio`: a debug build of the real app, which catches Tauri, WebView and linker problems on each OS. Linux installs the WebKitGTK/GTK packages for it.

Caches: npm (three lockfiles) and `Swatinem/rust-cache` for the root workspace and `apps/studio/src-tauri` (its own workspace). `agents.yml` (owned by agent-tooling) also runs `test:agents`.

## Release (`release.yml`)

Triggers: `workflow_dispatch` and a pushed tag `v*`.

| Platform | Bundles | Notes |
| --- | --- | --- |
| Windows | MSI, NSIS | WebView2 embedded bootstrapper (`packaging/tauri.windows.json`) |
| macOS | DMG, universal (arm64 + x64) | |
| Linux | AppImage, deb | |

- The `version` job refuses a tag that differs from `v<version>` in `apps/studio/src-tauri/tauri.conf.json`. Bump that version (and `Cargo.toml` of `src-tauri`) first.
- Tag push: builds, then the `draft` job runs `gh release create --draft` with all installers. Manual run: set `draft_tag` for a draft release; leave it empty to only get the installers as workflow artifacts (installers-windows, installers-macos, installers-linux).
- The workflow never passes `--draft=false` and has no publish step. A person reviews the draft, checks the checklist below, and publishes it in the GitHub UI.
- Only the `draft` job has `contents: write`.

### Unsigned by default

Without secrets the installers are unsigned: Windows SmartScreen warns, macOS Gatekeeper blocks the DMG's app until the user overrides it, and there are no updater artifacts. That is acceptable for internal testing, not for a public release.

### Optional signing: what you must provide

Add these in GitHub, Settings, Secrets and variables, Actions. The step "Configure signing" in `release.yml` enables a platform only when its whole set exists; a partial set silently stays unsigned, so check the job log for the "enabled" lines.

| Capability | Secrets | How to get them |
| --- | --- | --- |
| Windows code signing | `WINDOWS_CERTIFICATE` (base64 of the `.pfx`: `base64 -w0 cert.pfx`), `WINDOWS_CERTIFICATE_PASSWORD`; optional variable `WINDOWS_TIMESTAMP_URL` (default DigiCert) | An OV/EV code-signing certificate that is exportable as `.pfx`. EV certificates and cloud HSMs (Azure Trusted Signing and similar) usually are not exportable; use Tauri's `signCommand` instead, which means changing the step. |
| macOS signing and notarization | `APPLE_CERTIFICATE` (base64 of the Developer ID Application `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` (`Developer ID Application: Name (TEAMID)`), `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password), `APPLE_TEAM_ID` | Apple Developer Program membership. |
| Updater artifacts | `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | `npm run tauri -- signer generate` in `apps/studio`. Keep the private key out of the repository. |

Updater limits: the workflow only produces the signed update artifacts (`createUpdaterArtifacts`, `packaging/tauri.updater.json`). The app does not yet contain the updater plugin, the public key or an endpoint, and the release has no `latest.json`; that is the studio-app domain's work plus a hosting decision, and updates must stay opt-in per the release invariants.

## Packaging (`packaging/`)

- `tauri.windows.json`: Windows overrides merged with `--config`. **WebView2 policy:** embed Microsoft's small bootstrapper (about 1.8 MB), which installs the runtime if missing and needs network only then. The offline installer or a fixed runtime (about 180 MB more) is not shipped; revisit if offline installs are required.
- `tauri.updater.json`: enables updater artifacts, only merged when the updater key exists.
- `runtime-packs/`: ONNX Runtime packs for stems.

### ONNX Runtime packs

`crates/stems` loads ONNX Runtime dynamically from `<runtime_dir>/<provider>/` (`cuda`, `directml`, `coreml`, `cpu`), see `crates/stems/src/runtime.rs` and ADR 0004. Packs are **not** inside the installer: the CUDA pack is hundreds of MB, only NVIDIA machines need it, and NVIDIA's terms attach to it. They are built as separate assets with:

```bash
node packaging/runtime-packs/build-pack.mjs <pack-id> <source-dir> <out-dir> <ort-version>
# for example
node packaging/runtime-packs/build-pack.mjs directml-windows ./downloads/dml ./out 1.32.0
```

`packs.json` lists, per pack id (`cuda-windows`, `cuda-linux`, `directml-windows`, `coreml-macos`, `cpu-*`), the files that must exist in the source directory. The tool copies them to `<out>/<provider>/`, requires the license files, and writes `pack.json` and `SHA256SUMS`. It refuses when anything is missing. It downloads nothing: the source directory is the official ONNX Runtime release (MIT) plus, for CUDA, the NVIDIA libraries. The spike measured with ONNX Runtime 1.32.0 CUDA 13 builds (cublas 13.11, cudnn 9.29, cudart 13.5, curand 10.4, nvrtc 13.5, from NVIDIA's PyPI wheels); pin and record exact versions and hashes when the first pack is built. Source files must include `LICENSE` and `ThirdPartyNotices.txt` from ONNX Runtime and, for CUDA, `LICENSE-NVIDIA.txt` (the NVIDIA license text shipped with the wheels).

Not decided here (stems domain): where packs are hosted and how the app downloads and verifies them. This workflow does not build or upload packs.

### Plugins

`plugins/*` do not exist yet. The intended policy: first-party plugins are copied as complete directories (manifest plus entry point) into the app as Tauri `bundle.resources`, user-installed plugins live in the user data directory, and each bundled plugin's license goes into the third-party notices below. Wiring the resources needs a `bundle.resources` entry in `tauri.conf.json` (studio-app), added together with the first plugin.

## Release checklist (before publishing a draft)

- [ ] `ci` is green on all three platforms for the tagged commit.
- [ ] Installers were installed and launched on Windows, macOS and Linux. (macOS and the Linux bundles have not been run by an agent.)
- [ ] Signing status of each installer is known and acceptable; the unsigned warnings are in the release notes if not.
- [ ] **ADR 0005:** the Mint owners confirmed in writing the license for the ported `mix-rs` files; the ADR is updated. Until then the repository stays private and no release is public.
- [ ] **Signalsmith Stretch** (MIT) and Linear license files are kept with the vendored sources and listed in the notices.
- [ ] **ONNX models:** each shipped or downloadable model has a verified license: HT-Demucs weights (upstream MIT, the ONNX export's file page states none), Mel-Band RoFormer (training code and weights licenses differ). Unverified models are not bundled or linked from the app.
- [ ] **ONNX Runtime** (MIT) and its `ThirdPartyNotices.txt` ship in every pack.
- [ ] **NVIDIA redistributables** (cuBLAS, cuDNN, cudart, cuRAND, NVRTC): only the libraries NVIDIA's redistribution terms list as redistributable; the license text ships in the pack; the CUDA pack needs driver 580 or newer for CUDA 13. Confirm the current terms before the first CUDA pack is published.
- [ ] **DirectML** (`DirectML.dll`): Microsoft's redistribution terms checked.
- [ ] Rust and npm dependency licenses reviewed (`cargo` and `npm` license tooling is not wired into CI yet).
- [ ] Release notes written; the draft is published by a person.
