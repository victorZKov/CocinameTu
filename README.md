# CocinameTu

**Recetario familiar y editor de libros de cocina *Local-First & Zero-Cloud-AI*, escrito en Rust.**  
*Local-First & Zero-Cloud-AI family recipe manager and print-ready cookbook publisher built in Rust.*

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](./Cargo.toml)

---

## Filosofía / Core Philosophy

**CocinameTu** nace para digitalizar manuscritos culinarios familiares, analizarlos nutricionalmente sin alucinaciones, sugerir adaptaciones gastronómicas, compartirlos con cifrado de extremo a extremo e imprimir libros físicos con calidad editorial **sin depender de APIs de IA en la nube ni pagar tokens**.

1. **Zero-Cloud-AI:** Cero llamadas a OpenAI, Anthropic, Gemini Cloud o LLMs remotos. Todo procesamiento léxico, nutricional, sensorial y semántico ocurre en el dispositivo.
2. **Local-First estricto:** La fuente de verdad es un archivo SQLite local en tu dispositivo (`rusqlite` + FTS5 + `sqlite-vec`). Funciona 100 % offline.
3. **Nutrición y escalado sin alucinaciones:** Ningún modelo generativo hace cuentas nutricionales. La conversión de medidas caseras españolas (*"2 cdas de AOVE"*, *"1/2 vaso de leche"*, *"1 pizca de azafrán"*) a gramos, el cálculo de macros/alérgenos y el escalado no lineal de raciones son 100 % deterministas en Rust.
4. **Degradación elegante:** En dispositivos antiguos o Web sin NPU del sistema operativo, el parser determinista `heuristic-nlp` estructura texto OCR sucio o manuscritos en español directamente a `RecipeDocV1`.
5. **Privacidad E2EE Híbrida Post-Cuántica y edición impresa:** Compartición cifrada en cliente (`XChaCha20-Poly1305` con `#key`), buzón colaborativo post-cuántico `X-Wing` (`X25519` + `ML-KEM-768` FIPS 203) con verificación anti-MITM `#blake3_256(pubkey)`, firmas híbridas `Ed25519 + ML-DSA-65` (FIPS 204) y maquetación local de PDFs listos para imprenta (`typst`).

> **English summary:** CocinameTu is an offline-first, privacy-preserving family recipe manager and print-on-demand cookbook engine written in Rust. All OCR structuring, Spanish household measure conversions, nutritional & allergen calculations, non-linear serving scaling, and search run 100% locally on-device with zero cloud AI dependencies.

---

## Arquitectura de Crates (Rust Core)

Toda la lógica de dominio vive en un workspace modular de Rust (ver especificación completa en [`SPEC.md`](./SPEC.md)):

```text
CocinameTu/
├── Cargo.toml                  # Workspace raíz con dependencias centralizadas
├── SPEC.md                     # Especificación arquitectónica completa
├── UI_SPEC.md                  # Sistema de diseño visual "Mercado Fresco Pop" (Bento Grid Svelte 5)
├── AGENTS.md                   # Guardarraíles de ingeniería y calidad
├── progress.md                 # Estado actualizado del roadmap por fases
├── prompts/                    # Playbook de prompts fase a fase para agentes de IA (Spec-Driven Dev)
├── scripts/
│   └── download-embedding-model.sh # Descarga reproducible de modelos con verificación SHA-256
├── assets/
│   ├── nutrition_seed.sqlite   # Catálogo semilla compacto (163 alimentos + 30 sustituciones)
│   └── models/manifest.json    # Perfiles y sumas SHA-256 de modelos BERT/MiniLM/E5 (los .safetensors no se suben)
├── apps/
│   └── tauri-app/plugins/
│       ├── tauri-plugin-local-ocr/      # VisionKit (Swift) / ML Kit Text v2 (Kotlin) + fallback escritorio
│       ├── tauri-plugin-local-ai/       # FoundationModels / Gemini Nano (AICore) + LocalAiOrchestrator
│       └── tauri-plugin-mobile-security/# Keychain/FaceID, AndroidKeyStore/BiometricPrompt y WakeLock
└── crates/
    ├── domain/                 # RecipeDocV1, validación estricta y escalado no lineal
    ├── db/                     # SQLite (rusqlite bundled), FTS5 sin acentos, índice FLOAT[256] y fusión híbrida RRF
    ├── local-embed/            # Motor Candle en Rust: embeddings normalizados FLOAT[256] + modo ligero offline
    ├── nutrition/              # Conversión de medidas caseras a gramos, macros, alérgenos y mejoras
    ├── heuristic-nlp/          # Parser determinista de texto OCR/manuscritos en español (sin LLM)
    ├── importer/               # Extractor HTML schema.org/Recipe (JSON-LD/@graph) + limpiador espacial OCR
    ├── crypto/                 # E2EE Híbrido Post-Cuántico 100 % Rust puro (#key, X-Wing, Ed25519+ML-DSA-65, Argon2id)
    ├── sync-backup/            # Snapshots atómicos .tar.zst deduplicados + cifrado Argon2id + WebDAV / S3 (SigV4)
    ├── wasm-web/               # Bindings WebAssembly (wasm32-unknown-unknown) para PWA y colaboradores web
    ├── relay-server/           # Micro-servidor ciego en Axum (/v1/share, /v1/mailbox, /v1/print + rate-limit)
    └── seed-builder/           # Generador reproducible de nutrition_seed.sqlite + importador CSV BEDCA/USDA
```

*(Los módulos de las Fases 5 y 6 — `book-engine` con Typst, apps Svelte 5 / Tauri v2 y la plataforma web `cocinametu.es` pública + área privada `/app` con login QR post-cuántico — se incorporan en las siguientes fases según [`progress.md`](./progress.md)).*

---

## Inicio Rápido / Quick Start

### Requisitos
- **Rust** `1.80+` (`rustup`, `cargo`, `rustfmt`, `clippy`). No requiere instalar SQLite en el sistema gracias a `rusqlite` con `bundled`.

### Compilar, regenerar semilla y ejecutar tests

```bash
# 1. Regenerar (opcional) el catálogo nutricional SQLite desde crates/seed-builder
cargo run -p seed-builder -- --output assets/nutrition_seed.sqlite

# 2. Descargar (opcional) el modelo local de embeddings con verificación SHA-256 (~34 MB)
#    Nota: cargo test funciona 100 % offline sin este paso gracias al modo determinista ligero.
# ./scripts/download-embedding-model.sh bge-micro-v2

# 3. Ampliar (opcional) la semilla importando un CSV compatible con BEDCA / USDA
# cargo run -p seed-builder -- --output assets/nutrition_seed.sqlite --import-foods-csv ruta/bedca.csv

# 4. Verificar formato, compilación Wasm post-cuántica, linter estricto y batería completa de tests
cargo fmt --all -- --check
cargo check -p wasm-web --target wasm32-unknown-unknown
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## Estado del Roadmap

Consulta el desglose detallado en [`progress.md`](./progress.md):

- [x] **Fase 0:** Inicialización limpia del workspace, higiene Open Source y CI en runner local.
- [x] **Fase 1:** Dominio (`RecipeDocV1`), escalado no lineal, SQLite + FTS5 sin tildes, catálogo nutricional español/mediterráneo, motor nutricional determinista y parser OCR `heuristic-nlp` validado contra 20 recetas caseras reales.
- [x] **Fase 2:** Embeddings semánticos locales (`candle` 256d + `recipes_vec` + fusión RRF) e importador Web `schema.org/Recipe` + limpiador OCR.
- [x] **Fase 3:** Plugins móviles Tauri v2 de OCR nativo, IA local del SO con orquestador de fallback a Rust y seguridad biométrica + `WakeLock`.
- [x] **Fase 4:** Cifrado E2EE Híbrido Post-Cuántico (`XChaCha20-Poly1305`, `X-Wing`, `Ed25519 + ML-DSA-65`), snapshots `.tar.zst` (`Argon2id`) / WebDAV / S3, `wasm-web` y `relay-server` ciego en Axum.
- [ ] **Fase 5:** Interfaz Svelte 5 + Tauri v2 (Modo Cocina) y motor editorial Typst (`interior.pdf` + `cover.pdf`).
- [ ] **Fase 6:** Plataforma web `cocinametu.es` — web pública (landing, visor E2EE `/s/{id}#key` y buzón familiar `/m/{box_id}#pk_hash`) + área privada Desktop Bento (`/app`) con login QR post-cuántico (`X-Wing` + `Ed25519 + ML-DSA-65`), sincronización diferencial cifrada y despliegue Docker.

---

## Desarrollo Guiado por Especificación con IA (`prompts/`)

El directorio [`prompts/`](./prompts/) incluye el *playbook* completo de **Spec-Driven Development** para construir, auditar o reproducir el proyecto desde cero fase por fase con cualquier agente de programación (Antigravity, Claude Code, Gemini CLI, Cursor, Codex, OpenCode, etc.):

- [`prompts/README.md`](./prompts/README.md) — Flujo recomendado de sesión limpia por fase y criterios de verificación.
- [`prompts/01-phase-1-core-nutrition-nlp.md`](./prompts/01-phase-1-core-nutrition-nlp.md) — Dominio, SQLite+FTS5, semilla nutricional y parser heurístico OCR.
- [`prompts/02-phase-2-embeddings-hybrid-search-importer.md`](./prompts/02-phase-2-embeddings-hybrid-search-importer.md) — Embeddings locales `FLOAT[256]` (`candle`), búsqueda híbrida RRF e importador `schema.org/Recipe`.
- [`prompts/03-phase-3-mobile-native-ai-security.md`](./prompts/03-phase-3-mobile-native-ai-security.md) — Orquestador `OnDeviceAssistant` y plugins móviles Tauri v2 (OCR, IA local del SO y seguridad biométrica).
- [`prompts/04-phase-4-e2ee-backups-wasm-relay.md`](./prompts/04-phase-4-e2ee-backups-wasm-relay.md) — Cifrado E2EE híbrido post-cuántico (`X-Wing`, `ML-DSA-65`, `XChaCha20-Poly1305`), backups `.tar.zst`, `wasm-web` y `relay-server`.
- [`prompts/05-phase-5-typst-books-bento-ui.md`](./prompts/05-phase-5-typst-books-bento-ui.md) — Motor editorial `typst` (`interior.pdf` + `cover.pdf`) e interfaz Bento Grid Svelte 5 ([`UI_SPEC.md`](./UI_SPEC.md)).
- [`prompts/06-phase-6-plataforma-web-publica-area-privada.md`](./prompts/06-phase-6-plataforma-web-publica-area-privada.md) — Plataforma web `cocinametu.es` (sitio público + área privada Desktop Bento con login QR post-cuántico).

---

## Contribuir / Contributing

Lee [`CONTRIBUTING.md`](./CONTRIBUTING.md) y [`AGENTS.md`](./AGENTS.md) antes de abrir un Pull Request.

## Licencia / License

Distribuido bajo doble licencia **[MIT](./LICENSE-MIT) OR [Apache-2.0](./LICENSE-APACHE)**, a tu elección.
