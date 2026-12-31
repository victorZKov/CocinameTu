# Prompt Fase 2 — Embeddings Locales, Búsqueda Híbrida RRF e Importador Web

```text
Lee SPEC.md, AGENTS.md y progress.md, e inspecciona los crates ya implementados en el workspace.

1. Verificación inicial:
   - Ejecuta `cargo test --workspace` para confirmar que toda la Fase 1 está en verde y verifica que las casillas de la Fase 1 estén marcadas `[x]` en `progress.md`.

2. Implementa ÚNICAMENTE la Fase 2 de SPEC.md:
   - `crates/local-embed`: motor de embeddings locales en Rust (`candle`) que devuelva vectores normalizados `FLOAT[256]`. Incluye un script o comando reproducible para descargar el modelo multilingüe pequeño a `assets/models/` con verificación SHA-256, ADEMÁS de un modo ligero/fixture determinista para que `cargo test --workspace` funcione rápido y offline sin requerir descargar 25 MB en cada ejecución de CI.
   - `crates/db`: integra búsqueda vectorial (`sqlite-vec` o almacenamiento vectorial compatible sin conflictos C con `rusqlite` bundled) y el motor de búsqueda híbrida RRF (`Reciprocal Rank Fusion`) combinando `recipes_fts` (léxico) + similitud vectorial + extractor de filtros explícitos en lenguaje natural (tiempo máximo, picante/sabor, categoría y exclusiones dietéticas).
   - `crates/importer`: extractor de recetas web capaz de parsear bloques `application/ld+json` (`schema.org/Recipe`, incluyendo variantes `@graph` y arrays) desde HTML crudo y convertirlos a `RecipeDocV1` sin usar IA, más un limpiador espacial de texto OCR.

3. Cierre de Fase 2:
   - Comprueba la compatibilidad de versiones en `[workspace.dependencies]` antes de compilar para evitar conflictos con `rusqlite` bundled.
   - Añade tests de integración para el importador HTML (con varios formatos reales de blogs) y para la búsqueda híbrida RRF sin romper ningún test de la Fase 1.
   - Ejecuta `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace`.
   - Marca `[x]` la Fase 2 en `progress.md`, haz commit (`feat(phase-2): ...`) y `git push` si el remoto está configurado. No empieces la Fase 3.
```
