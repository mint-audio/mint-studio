# Engineering and verification

Start with the owning domain: read its card, the contracts it relies on, and the existing callers and tests. Preserve behavior at the same boundaries: the engine protocol, the plugin API, the mapping format and the theme tokens.

- **Real-time safety.** No allocation, locks, I/O, logging or blocking calls on the audio thread. The UI and plugins reach the engine only through the command queue.
- **Failure isolation.** A plugin, a model, a device or a source failing must show a clear, named error and never crash Studio or stop the audio. Distinguish "failed" from "empty".
- **Measure.** Latency, split times and CPU/GPU use are reported from runs on this machine (RTX 3060 under WSL) or the user's Windows desktop, with the command that produced them.
- **Privacy.** Keep tokens in the OS keychain, never in files or logs. Library content and user audio never appear in fixtures or docs; generate audio.
- **Cross-platform.** Anything platform-specific sits behind a trait with a tested fallback. Say which OS a result was measured on.
- **Validate** with the smallest meaningful test or build (`npm run agents -- affected` lists them). A successful build does not establish that audio plays, a device responds, or a GPU is used; show evidence.

Publication, signing and deployment need explicit authorization from the user. Do not commit or push unless asked.
