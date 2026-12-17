# ADR 0005: Reusing Mint code (mix-rs, order, arrange)

Status: Accepted (with a condition below)

## Context

Mint Studio reuses Mint's `mix-rs` (grid, stretch, filter, track, order, arrange, mash) instead of rewriting it. The Mint checkout has no `LICENSE` file at its root, and `mix-rs` bundles third-party code (Signalsmith Stretch and Linear, each with its own license file under `vendor/`). The project owner directs both repositories and instructed the reuse.

## Decision

- Code is ported by extraction into `crates/mix` and `crates/automix`, keeping the third-party license files with the vendored sources.
- Mint-specific dependencies (`mint-analysis-lease`, server types) are replaced by small local interfaces, not copied.
- Every ported file records its origin path in a header comment and in `crates/mix/PORTING.md`.
- Mint is never modified. No private content, tokens or library data come along.
- Condition: before the first public release the Mint owners confirm in writing (an update to this ADR) the license under which Studio redistributes the ported files. Until then the repository stays private and unpublished.

## Consequences

Studio and Mint share algorithms, so fixes may need to move both ways by hand. A cheaper, explicit boundary (the `automix` pure API and the `mix` crate) keeps that tractable.
