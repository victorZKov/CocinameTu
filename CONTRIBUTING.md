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

Ejecuta estos comandos localmente y asegúrate de que terminan en verde sin ningún *warning*:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo deny check advisories licenses bans sources
pnpm audit --prod
```

*(Requiere [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) instalado, p. ej. `cargo install cargo-deny --locked --version 0.21.0`).*

El CI del repositorio no se ejecuta de forma automática en los pull requests. Corre en un runner propio, solo con los commits de `main` o cuando un mantenedor lo lanza a mano después de leer el cambio. Por eso las comprobaciones anteriores deben pasar en tu máquina antes de abrir el PR.

Si modificas los datos base de [`crates/seed-builder`](./crates/seed-builder), regenera la semilla antes de hacer commit:

```bash
cargo run -p seed-builder -- --output assets/nutrition_seed.sqlite
```

## Actualización de Digests en el `Dockerfile`

Todas las imágenes externas del [`Dockerfile`](./Dockerfile) (`rust`, `node` y `debian`) deben estar fijadas por digest multi-arquitectura (`@sha256:...`) y nunca instalar herramientas mediante tuberías hacia un intérprete (`curl ... | bash`). Para actualizar una etiqueta:

1. Consulta el digest de la lista de manifiestos multi-arquitectura publicada en Docker Hub:
   ```bash
   docker buildx imagetools inspect rust:1.93-bookworm | grep Digest
   docker buildx imagetools inspect node:22.24.0-bookworm-slim | grep Digest
   docker buildx imagetools inspect debian:bookworm-slim | grep Digest
   ```
2. Actualiza simultáneamente el comentario de etiqueta, la referencia `etiqueta@sha256:<digest>` en el `Dockerfile` y ejecuta la comprobación local:
   ```bash
   ./scripts/check-dockerfile-pins.sh
   ```

## Comunicación de Vulnerabilidades de Seguridad

**No abras incidencias ni Pull Requests públicos para reportar fallos de seguridad.** Consulta [`SECURITY.md`](./SECURITY.md) para enviar un aviso confidencial mediante el formulario privado de vulnerabilidades de GitHub.

## Licencia de las Contribuciones

Cualquier contribución enviada a este repositorio se distribuye bajo la doble licencia **MIT OR Apache-2.0** definida en [`LICENSE`](./LICENSE).
