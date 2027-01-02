# AGENTS.md — Operating Rules of the Repository

> English translation of [`AGENTS.md`](./AGENTS.md). If they differ, the Spanish version applies.

## Source of Truth
Read `SPEC.md` and `progress.md` before writing code. Every architectural decision must respect the **Local-First & Zero-Cloud-AI** design. Tick the `[x]` boxes in `progress.md` only when the corresponding phase has been verified and all its checks pass.

## Strict Guardrails
1. **No calls to cloud AI:** Do not add SDKs or HTTP calls to OpenAI, Anthropic, Gemini Cloud, Cohere or similar services.
2. **Clean and safe Rust:**
   - `.unwrap()`, `.expect()`, `panic!()` and `todo!()` are forbidden in code outside `#[cfg(test)]`.
   - Use `thiserror` in the library crates (`crates/*`) and explicit, serialisable error types at the Tauri/Wasm boundary.
   - Keep all versions in `[workspace.dependencies]` in the root `Cargo.toml`.
3. **Separation of layers:** Svelte/TypeScript only renders state and dispatches commands. Nutrition calculations, recipe scaling, parsing and encryption must not be implemented in TypeScript.
4. **Incremental work:** Implement only the phase requested in the current prompt. Do not create broken skeletons of future phases that stop the workspace from compiling.

## Definition of "Done" for Each Phase
Before considering a task complete, you must run these commands and they must all pass:
- `cargo fmt --all -- --check`
- `cargo clippy --locked --workspace --all-targets -- -D warnings`
- `cargo test --locked --workspace`
