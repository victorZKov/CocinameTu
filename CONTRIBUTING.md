# Guía de Contribución (`CONTRIBUTING.md`)

¡Gracias por tu interés en contribuir a **CocinameTu**! Para mantener el núcleo en Rust rápido, determinista, privado y libre de deuda técnica, todas las contribuciones deben respetar [`SPEC.md`](./SPEC.md) y [`AGENTS.md`](./AGENTS.md).

## Principios Innegociables

1. **Zero-Cloud-AI:** No añadas SDKs ni clientes HTTP hacia servicios de IA en la nube (OpenAI, Anthropic, Gemini Cloud, Cohere, etc.). Todo procesamiento de lenguaje, visión, nutrición y búsqueda debe ejecutarse localmente en el dispositivo.
2. **Rust seguro y sin pánicos en producción:**
   - Queda prohibido usar `.unwrap()`, `.expect()`, `panic!()` o `todo!()` fuera de bloques `#[cfg(test)]` (los crates aplican `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)]`).
   - Usa `thiserror` en los crates de librería (`crates/*`) y errores explícitos serializables (`Serialize`/`Deserialize`) para cruzar fronteras FFI / Tauri / WebAssembly.
   - Centraliza todas las versiones de dependencias en `[workspace.dependencies]` dentro del [`Cargo.toml`](./Cargo.toml) raíz.
3. **Separación estricta de capas:** Cuando se trabaje en la interfaz (Svelte 5 / TypeScript), la UI solo renderiza estado y despacha comandos. El cálculo nutricional, escalado no lineal, parsing y cifrado viven exclusivamente en Rust.
4. **Desarrollo incremental por fases:** No introduzcas esqueletos incompletos que rompan la compilación del workspace; sigue el orden de fases de [`progress.md`](./progress.md).

## Verificación Obligatoria Antes de Abrir un PR

Ejecuta estos tres comandos localmente y asegúrate de que terminan en verde sin ningún *warning*:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

El CI del repositorio no se ejecuta de forma automática en los pull requests. Corre en un runner propio, solo con los commits de `main` o cuando un mantenedor lo lanza a mano después de leer el cambio. Por eso las tres órdenes anteriores deben pasar en tu máquina antes de abrir el PR.

Si modificas los datos base de [`crates/seed-builder`](./crates/seed-builder), regenera la semilla antes de hacer commit:

```bash
cargo run -p seed-builder -- --output assets/nutrition_seed.sqlite
```

## Comunicación de Vulnerabilidades de Seguridad

**No abras incidencias ni Pull Requests públicos para reportar fallos de seguridad.** Consulta [`SECURITY.md`](./SECURITY.md) para enviar un aviso confidencial mediante el formulario privado de vulnerabilidades de GitHub.

## Licencia de las Contribuciones

Cualquier contribución enviada a este repositorio se distribuye bajo la doble licencia **MIT OR Apache-2.0** definida en [`LICENSE`](./LICENSE).
