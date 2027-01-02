# Contribution Guide (`CONTRIBUTING.md`)

> English translation of [`CONTRIBUTING.md`](./CONTRIBUTING.md). If they differ, the Spanish version applies.

Thank you for your interest in contributing to **CocinameTu**! To keep the Rust core fast, deterministic, private and free of technical debt, all contributions must respect [`SPEC.md`](./SPEC-en.md) and [`AGENTS.md`](./AGENTS-en.md).

## Non-Negotiable Principles

1. **Zero-Cloud-AI:** Do not add SDKs or HTTP clients for cloud AI services (OpenAI, Anthropic, Gemini Cloud, Cohere, etc.). All language, vision, nutrition and search processing must run locally on the device.
2. **Safe Rust without panics in production:**
   - Using `.unwrap()`, `.expect()`, `panic!()` or `todo!()` outside `#[cfg(test)]` blocks is forbidden (the crates apply `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)]`).
   - Use `thiserror` in the library crates (`crates/*`) and explicit, serialisable errors (`Serialize`/`Deserialize`) to cross FFI / Tauri / WebAssembly boundaries.
   - Keep all dependency versions in `[workspace.dependencies]` in the root [`Cargo.toml`](./Cargo.toml).
3. **Strict separation of layers:** When working on the interface (Svelte 5 / TypeScript), the UI only renders state and dispatches commands. Nutrition calculations, non-linear scaling, parsing and encryption live only in Rust.
4. **Incremental development by phases:** Do not introduce incomplete skeletons that break the workspace build; follow the order of phases in [`progress.md`](./progress-en.md).

## Required Checks Before Opening a PR

Run these commands locally and make sure they all pass without any warning:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo deny check advisories licenses bans sources
pnpm audit --prod
```

*(Requires [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny), e.g. `cargo install cargo-deny --locked --version 0.21.0`).*

The repository's CI does not run automatically on pull requests. It runs on a self-hosted runner, only for commits on `main` or when a maintainer starts it by hand after reading the change. For this reason, the checks above must pass on your machine before you open the PR.

If you change the base data in [`crates/seed-builder`](./crates/seed-builder), regenerate the seed data before committing:

```bash
cargo run -p seed-builder -- --output assets/nutrition_seed.sqlite
```

## Updating Digests in the `Dockerfile`

All external images in the [`Dockerfile`](./Dockerfile) (`rust`, `node` and `debian`) must be pinned by multi-architecture digest (`@sha256:...`). Never install tools by piping a download into an interpreter (`curl ... | bash`). To update a tag:

1. Look up the digest of the multi-architecture manifest list published on Docker Hub:
   ```bash
   docker buildx imagetools inspect rust:1.93-bookworm | grep Digest
   docker buildx imagetools inspect node:22.24.0-bookworm-slim | grep Digest
   docker buildx imagetools inspect debian:bookworm-slim | grep Digest
   ```
2. Update both the tag comment and the `tag@sha256:<digest>` reference in the `Dockerfile`, then run the local check:
   ```bash
   ./scripts/check-dockerfile-pins.sh
   ```

## Reporting Security Vulnerabilities

**Do not open public issues or pull requests to report security flaws.** See [`SECURITY.md`](./SECURITY-en.md) to send a confidential report through GitHub's private vulnerability form.

## Licence of Contributions

Any contribution submitted to this repository is distributed under the dual **MIT OR Apache-2.0** licence defined in [`LICENSE`](./LICENSE).
