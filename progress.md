# Roadmap & Implementation Progress (`progress.md`)

Este documento refleja el estado real de implementación frente a [`SPEC.md`](./SPEC.md) §9.

| Fase | Alcance | Crates / Módulos | Estado | Verificación |
| :--- | :--- | :--- | :---: | :--- |
| **Fase 0** | Inicialización limpia del workspace, higiene Open Source y CI local | `Cargo.toml`, `.github/workflows/ci.yml` | ✅ Completada | `cargo fmt`, `clippy -D warnings`, `cargo test` |
| **Fase 1** | Dominio, catálogo nutricional español/mediterráneo, SQLite+FTS5, nutrición determinista y parser OCR heurístico | `crates/domain`, `crates/db`, `crates/nutrition`, `crates/heuristic-nlp`, `crates/seed-builder` | ✅ Completada | 12 tests en verde, incl. suite E2E de 20 recetas caseras reales (100 % cobertura nutricional) |
| **Fase 2** | Búsqueda semántica local (`candle` `FLOAT[256]` + `sqlite-vec` + fusión híbrida RRF) e importador Web `schema.org/Recipe` | `crates/local-embed`, `crates/importer` | ⏳ Pendiente | Consultas semánticas offline en `< 50 ms` |
| **Fase 3** | Plugins móviles Tauri v2 de OCR nativo, LLM del SO (`FoundationModels` / `Gemini Nano`) con fallback a Rust y seguridad biométrica | `tauri-plugin-local-ocr`, `tauri-plugin-local-ai`, `tauri-plugin-mobile-security` | ⏳ Pendiente | Tests de contrato de `OnDeviceAssistant` |
| **Fase 4** | Cifrado E2EE (`XChaCha20-Poly1305`), backups `.tar.zst` + WebDAV/S3, bindings WebAssembly y relay ciego en Axum | `crates/crypto`, `crates/sync-backup`, `crates/wasm-web`, `crates/relay-server` | ⏳ Pendiente | Test E2EE con clave en `#fragment` + Wasm |
| **Fase 5** | Interfaz Svelte 5 + Tauri v2 (Modo Cocina) y motor editorial Typst (`interior.pdf` + `cover.pdf`) | `apps/ui-shared`, `apps/tauri-app`, `apps/web-pwa`, `crates/book-engine` | ⏳ Pendiente | Compilación local `< 2 s` de libro de 20 recetas con sangrado y lomo exactos |

## Detalle de Entregables Verificados

### Fase 0 & Fase 1 (Completadas)
- **`crates/domain`**: Esquema `RecipeDocV1`, validación estricta de invariantes, UUIDv7, normalización sin diacríticos y motor de escalado no lineal (`Linear`, `SublinearSpice`, `Leavening`, `FixedFrying`).
- **`crates/db`**: Persistencia local `rusqlite` (`bundled`), migraciones completas de `SPEC.md`, operaciones CRUD transaccionales, soft-delete y búsqueda léxica FTS5 insensible a acentos (`unicode61 remove_diacritics 2`) con ranking BM25.
- **`crates/seed-builder` & `assets/nutrition_seed.sqlite`**: Semilla reproducible de 164 KB con **163 ingredientes esenciales** de la cocina española y mediterránea (densidades reales g/ml, pesos unitarios, macros por 100 g, alérgenos UE, rol culinario y perfil de sabor), **30 reglas de sustitución verificadas** (`lower_fat`, `gluten_free`, `vegan`, `boost_umami`, `reduce_sugar`) e importador CSV para ampliaciones con BEDCA / USDA.
- **`crates/nutrition`**: Conversión determinista de medidas caseras españolas (`cucharada`, `cucharadita`, `vaso`, `taza`, `pizca`, `diente`, `unidades`, `g`, `kg`, `ml`, `l`, etc.) a gramos, cálculo exacto de macros/alérgenos por ración, `confidence_coverage` y motor de sugerencias con atribución porcentual de nutrientes.
- **`crates/heuristic-nlp`**: Estructuración determinista en Rust (0 LLMs) de texto OCR sucio o manuscrito en español hacia `RecipeDocV1`, extrayendo tiempos (`timer_seconds`), temperaturas (`temperature_celsius`, incl. *"horno fuerte/medio/suave"*), categoría e inferencia de `FlavorProfile`.
