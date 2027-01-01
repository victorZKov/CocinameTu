# AGENTS.md — Reglas Operativas del Repositorio

## Fuente de Verdad
Lee `SPEC.md` y `progress.md` antes de escribir código. Toda decisión arquitectónica debe respetar el diseño **Local-First & Zero-Cloud-AI**, actualizando las casillas `[x]` en `progress.md` únicamente cuando la fase correspondiente esté verificada en verde.

## Guardarraíles Estrictos
1. **Cero llamadas a IA en la nube:** No añadas SDKs ni llamadas HTTP a OpenAI, Anthropic, Gemini Cloud, Cohere ni similares.
2. **Rust limpio y seguro:**
   - Prohibido `.unwrap()`, `.expect()`, `panic!()` o `todo!()` en código fuera de `#[cfg(test)]`.
   - Usa `thiserror` en los crates de librería (`crates/*`) y tipos de error explícitos serializables para la frontera Tauri/Wasm.
   - Centraliza versiones en el `[workspace.dependencies]` del `Cargo.toml` raíz.
3. **Separación de capas:** Svelte/TypeScript solo renderiza estado y despacha comandos. Prohibido implementar cálculo nutricional, escalado de recetas, parsing o cifrado en TypeScript.
4. **Trabajo incremental:** Implementa únicamente la fase solicitada en el prompt actual. No crees esqueletos rotos de fases futuras que impidan compilar el workspace.

## Criterio de "Terminado" por Fase
Antes de dar una tarea por completada, debes ejecutar y dejar en verde:
- `cargo fmt --all -- --check`
- `cargo clippy --locked --workspace --all-targets -- -D warnings`
- `cargo test --locked --workspace`