# CocinameTu

[Versión en español](./README.md)

> English translation of [`README.md`](./README.md). If they differ, the Spanish version applies.

**Local-First & Zero-Cloud-AI family recipe manager and print-ready cookbook publisher, built in Rust and Svelte 5.**

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.92%2B-orange.svg)](./Cargo.toml)

---

## Core Philosophy

**CocinameTu** was created to digitise handwritten family recipes, analyse their nutrition without hallucinations, suggest adaptations of the dishes, share them with post-quantum end-to-end encryption and print physical books of publishing quality **without depending on cloud AI APIs or paying for tokens**.

1. **Zero-Cloud-AI:** No calls to OpenAI, Anthropic, Gemini Cloud or remote LLMs. All lexical, nutritional, sensory and semantic processing happens on the device.
2. **Strictly Local-First:** The source of truth is a local SQLite file on your device (`rusqlite` + FTS5 + `recipes_vec`). It works 100% offline, including `.woff2` fonts and SVG icons packaged locally.
3. **Nutrition and scaling without hallucinations:** No generative model calculates nutrition. Converting Spanish household measures (*"2 cdas de AOVE"*, 2 tbsp of extra virgin olive oil; *"1/2 vaso de leche"*, 1/2 glass of milk; *"1 pizca de azafrán"*, 1 pinch of saffron) to grams, calculating macros/allergens and scaling servings non-linearly are all 100% deterministic in Rust.
4. **Graceful degradation:** On older devices, or on the Web without the operating system's NPU, the deterministic `heuristic-nlp` parser structures noisy OCR text or handwritten recipes in Spanish directly into `RecipeDocV1`.
5. **Hybrid Post-Quantum E2EE Privacy and print publishing:** Client-side encrypted sharing (`XChaCha20-Poly1305` with `#key`), post-quantum collaborative mailbox `X-Wing` (`X25519` + `ML-KEM-768` FIPS 203) with anti-MITM verification `#blake3_256(pubkey)`, hybrid signatures `Ed25519 + ML-DSA-65` (FIPS 204) and local typesetting of print-ready PDFs (`typst` + `typst-pdf`).

---

## Monorepo Architecture (Cargo + pnpm)

All business logic, cryptography and typesetting live in shared Rust crates, while Svelte 5 only renders state and dispatches typed commands (see [`SPEC.md`](./SPEC-en.md) and [`UI_SPEC.md`](./UI_SPEC-en.md)):

```text
CocinameTu/
├── Cargo.toml                  # Root Rust workspace with centralised dependencies
├── package.json                # Root frontend workspace (pnpm + Svelte 5 + Vite)
├── Dockerfile                  # Single multi-stage image (web-pwa Wasm + blind relay-server)
├── docker-compose.yml          # Hardened self-hosted deployment for cocinametu.es
├── SPEC.md                     # Local-First & Zero-Cloud-AI architecture specification
├── UI_SPEC.md                  # "Mercado Fresco Pop" visual design system (Bento Grid)
├── SHARING_SPEC.md             # Self-hosted and offline sharing specification (Phase 7)
├── BUZONES_SPEC.md             # Shared mailboxes specification (Phase 9)
├── AGENTS.md                   # Engineering and quality guardrails
├── progress.md                 # Current status of the roadmap by phase
├── *-en.md                     # English translations of the documents above
├── prompts/                    # Phase-by-phase prompt playbook for AI agents
├── scripts/
│   └── download-embedding-model.sh # Reproducible model download with SHA-256 verification
├── assets/
│   ├── nutrition_seed.sqlite   # Compact seed catalogue (163 foods + 30 substitutions)
│   ├── models/manifest.json    # Profiles and SHA-256 sums of BERT/MiniLM/E5 models
│   └── typst_templates/        # Print templates (classic_family, modern_bento, kitchen_coil, cover_spread)
├── apps/
│   ├── ui-shared/              # "Mercado Fresco Pop" Svelte 5 components + offline .woff2 fonts
│   ├── tauri-app/              # Tauri v2 cross-platform shell (Desktop, iOS, Android)
│   │   ├── src-tauri/          # Rust orchestrator and IPC (#[tauri::command])
│   │   └── plugins/
│   │       ├── tauri-plugin-local-ocr/      # VisionKit (Swift) / ML Kit Text v2 (Kotlin) + desktop fallback
│   │       ├── tauri-plugin-local-ai/       # FoundationModels / Gemini Nano (AICore) + LocalAiOrchestrator
│   │       └── tauri-plugin-mobile-security/# FaceID/BiometricPrompt, WakeLock and share menu (key vault not connected)
│   └── web-pwa/                # cocinametu.es website (/ home page, /s/#key received recipe, /app recipe book, /tecnico, /privacidad, /aviso-legal)
└── crates/
    ├── domain/                 # RecipeDocV1, strict validation and non-linear scaling
    ├── db/                     # SQLite (rusqlite bundled), accent-insensitive FTS5, FLOAT[256] index and RRF hybrid fusion
    ├── local-embed/            # Candle engine in Rust: normalised FLOAT[256] embeddings + lightweight offline mode
    ├── nutrition/              # Household measures to grams, macros, allergens and variants
    ├── heuristic-nlp/          # Deterministic parser for OCR/handwritten text in Spanish (no LLM)
    ├── importer/               # schema.org/Recipe HTML extractor (JSON-LD/@graph) + spatial OCR cleaner
    ├── crypto/                 # Hybrid Post-Quantum E2EE (#key, X-Wing, PQC QR Auth, Ed25519+ML-DSA-65, Argon2id)
    ├── book-engine/            # Local curator, >= 220 DPI audit and Typst compiler (interior.pdf + cover.pdf)
    ├── sync-backup/            # Deduplicated atomic .tar.zst snapshots + Argon2id encryption + WebDAV + .cocina files
    ├── wasm-web/               # WebAssembly bindings (wasm32-unknown-unknown): X-Wing QR, E2EE sync and OPFS storage
    ├── relay-server/           # Blind Axum server with local disk storage (/v1/qr, /v1/sync, /v1/share, /v1/mailbox, /v1/print + static SPA CSP/COOP/COEP)
    └── seed-builder/           # Reproducible generator of nutrition_seed.sqlite, BEDCA/USDA CSV and PWA Wasm package
```

---

## Build and Run Guide

### Requirements
- **Rust** `1.92+` (`rustup target add wasm32-unknown-unknown`, `rustfmt`, `clippy`). You do not need to install SQLite or a global `wasm-bindgen-cli` on the system.
- **Node.js** `22+` and **pnpm** `10+`.
- **Linux (only to build the desktop graphical binary with `--features desktop-wry` / CI):** WebKitGTK 4.1 and GTK 3 development headers (`sudo apt-get install -y build-essential pkg-config libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev librsvg2-dev patchelf`).

### 1. Full Check of the Rust Core and Frontend

```bash
# Check formatting, post-quantum Wasm build, strict linter and Rust tests
cargo fmt --all -- --check
cargo check --locked -p wasm-web --target wasm32-unknown-unknown
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace

# Install frontend dependencies, run svelte-check + strict tsc and package the PWA + Tauri UI
pnpm install
pnpm check
pnpm build
```

### 2. Web PWA (`apps/web-pwa` + `crates/wasm-web`)

```bash
# Builds wasm-web for wasm32-unknown-unknown, generates local bindings and starts the development server
pnpm --filter @recetario/web-pwa dev

# Generates the 100% offline static production bundle in apps/web-pwa/dist/
pnpm --filter @recetario/web-pwa build
```

### 3. Native Desktop, iOS and Android App (`apps/tauri-app`)

```bash
# Fast UI development with Vite
pnpm --filter @recetario/tauri-app dev

# Build the native desktop app with a WebView window (macOS / Windows / Linux with webkit2gtk)
# Requires @tauri-apps/cli (`pnpm dlx @tauri-apps/cli build -- --features desktop-wry`)
cd apps/tauri-app && pnpm dlx @tauri-apps/cli dev -- --features desktop-wry

# Initialise and build the Tauri v2 mobile targets (requires Xcode on macOS / Android SDK+NDK)
cd apps/tauri-app && pnpm dlx @tauri-apps/cli ios init
cd apps/tauri-app && pnpm dlx @tauri-apps/cli android init
```

The desktop app creates and opens recipe links at `https://cocinametu.es`. To test sharing and importing locally, start the server from section 4 and pass its address to the app with `COCINAMETU_RELAY_URL`. Only `https://` addresses, or `http://` addresses of the same machine (`127.0.0.1`, `localhost`), are accepted:

```bash
cd apps/tauri-app && COCINAMETU_RELAY_URL=http://127.0.0.1:8787 pnpm dlx @tauri-apps/cli dev -- --features desktop-wry
```

The `.cocina` file and the direct QR code work without a server.

#### Checklist before publishing on Android (Google Play)
- Complete Google Play's **Data safety** form after checking in the Android log that the ML Kit Text Recognition SDK still sends no diagnostics or usage data (see the [Privacy](#privacy) section).

### 4. Single Deployment of `cocinametu.es` (`crates/relay-server` + `apps/web-pwa`)

The `recetario-relay-server` binary can serve both the blind post-quantum API (`/v1/qr/*`, `/v1/sync/*`, `/v1/share/*`, `/v1/mailbox/*`, `/v1/print/*`) and the static bundle in `apps/web-pwa/dist` (`/`, `/s/{id}#key`, `/m/{box_id}#pk_hash`, `/app`) with `CSP`, `COOP/COEP`, `CORP` and `HSTS` headers:

```bash
# Run directly on your machine, serving the built static files and blind data on disk
pnpm --filter @recetario/web-pwa build
RELAY_STATIC_DIR=apps/web-pwa/dist RELAY_DATA_DIR=/tmp/cocinametu-relay RELAY_BIND_ADDR=127.0.0.1:8787 cargo run --locked -p recetario-relay-server

# The home page offers the Android app for download from ./descargas/cocinametu.apk
# Or a hardened container deployment (read-only rootfs, non-root user)
docker compose up --build -d
```

The server is 100% self-hosted: it stores the encrypted links and mailboxes on its own disk (`RELAY_DATA_DIR`, with `index.sqlite` and `spaces.sqlite`) and does not use Cloudflare R2, S3 or any other external storage. Without `RELAY_DATA_DIR` it keeps everything in memory and loses it when it stops. Main variables:

| Variable | Default | Effect |
|---|---|---|
| `RELAY_DATA_DIR` (alias `DATA_DIR`) | not set: memory | Folder of the on-disk store |
| `MAX_STORAGE_GB` | `20` | Total disk quota; once it is used up, uploads receive `507` |
| `SHARE_TTL_DAYS` | `90` | Default and maximum expiry of links (1 to 365 days). Also the days without activity after which an empty mailbox is deleted |
| `RELAY_MAX_MAILBOXES` | `10000` | Mailboxes registered at the same time; beyond that, new registrations receive `507` |
| `RELAY_MAX_SPACES` | `10000` | Shared mailboxes open at the same time; beyond that, `507 space_limit_reached` |
| `RELAY_SPACES_PER_IP_PER_DAY` | `20` | Calls to `POST /v1/spaces` from each IP every 24 hours, whether or not they create the mailbox; beyond that, `429 space_create_rate_limited`. The count starts again when the server restarts |
| `RELAY_SPACE_MAX_MEMBERS` | `50` | Members of each shared mailbox, from 1 to 50; beyond that, `507 space_members_full` |
| `RELAY_SPACE_MAX_RECIPES` | `500` | Recipes in each shared mailbox, not counting withdrawn ones; beyond that, `507 space_recipes_full` |
| `RELAY_SPACE_MAX_MB` | `500` | MiB of each shared mailbox, counting recipes and log entries; beyond that, `507 space_full` |
| `RELAY_SPACE_MAX_REQUESTS` | `20` | Unanswered join requests of each shared mailbox; beyond that, `507 space_requests_full` |
| `RELAY_SPACE_MAX_EVENTS` | `4900` | Entries in the log of each shared mailbox, from 1 to 4900; beyond that, `507 space_events_full`. Removals, key changes and closing are accepted up to 5,000 |
| `RELAY_SPACES_MAX_STORAGE_GB` | `10` | Disk for all shared mailboxes; accepts decimals. Beyond that, `507 space_storage_full`. What they use also counts towards `MAX_STORAGE_GB` |
| `RELAY_PUBLIC_BASE_URL` | `https://cocinametu.es` | Public origin of the temporary PDF URLs |
| `PRINT_CHECKOUT_BASE_URL` | — | Enables the hosted print checkout |
| `RELAY_TRUSTED_PROXY_HOPS` | `0` | Number of your own reverse proxies in front of the server (see below) |
| `RELAY_HSTS_INCLUDE_SUBDOMAINS` | not set | With `1` or `true`, the `Strict-Transport-Security` header includes `includeSubDomains` |
| `RELAY_HSTS_PRELOAD` | not set | With `1` or `true`, the header includes `preload`; it needs the previous variable |
| `RELAY_HEADER_READ_TIMEOUT_SECS` | `10` | Time limit for receiving the headers of a request; it also closes unused connections |
| `RELAY_BODY_IDLE_TIMEOUT_SECS` | `30` | Maximum time without receiving data from the body of a request (`408`) |
| `RELAY_REQUEST_TIMEOUT_SECS` | `120` | Maximum time until the server starts to respond (`408`) |
| `RELAY_MAX_CONNECTIONS` | `1024` | Connections served at the same time |

The request limit applies per IP address. With `RELAY_TRUSTED_PROXY_HOPS=0` the server uses the address of the connection and ignores `X-Forwarded-For`, which is correct when it receives connections directly. Behind your own reverse proxies you must say how many there are: with `1` (the value in `docker-compose.yml`) the server takes the last value of `X-Forwarded-For`; with `2`, the second to last, and the proxy closest to the server must keep the header it receives from the previous one (in Caddy, `trusted_proxies`). A number lower than the real one makes all visitors share a single limit; a higher one lets a visitor choose the address they are counted under. The full list of variables, the HTTP contract and the pending work are in [`SHARING_SPEC.md`](./SHARING_SPEC-en.md).

`docker-compose.yml` limits the resources of the `cocinametu-web` container with `mem_limit: 1g`, `memswap_limit: 1g` (no extra swap beyond 1 GiB of RAM) and `pids_limit: 256`. Adjust these three keys in `docker-compose.yml` to the available memory and expected load of the host machine.

---

## Roadmap Status

See the detailed breakdown in [`progress.md`](./progress-en.md):

- [x] **Phase 0:** Clean workspace initialisation, Open Source hygiene and CI on a local runner.
- [x] **Phase 1:** Domain (`RecipeDocV1`), non-linear scaling, SQLite + accent-insensitive FTS5, Spanish/Mediterranean nutrition catalogue, deterministic nutrition engine and `heuristic-nlp` OCR parser validated against 20 real home recipes.
- [x] **Phase 2:** Local semantic embeddings (`candle` 256d + `recipes_vec` + RRF fusion) and `schema.org/Recipe` web importer + OCR cleaner.
- [x] **Phase 3:** Tauri v2 mobile plugins for native OCR, the operating system's local AI with an orchestrator that falls back to Rust, biometric identification + `WakeLock`. The security plugin's key vault is not connected to the app.
- [x] **Phase 4:** Hybrid Post-Quantum E2EE encryption (`XChaCha20-Poly1305`, `X-Wing`, `Ed25519 + ML-DSA-65`), `.tar.zst` snapshots (`Argon2id`) / WebDAV, `wasm-web` and blind `relay-server` in Axum. The S3 client from this phase was removed in Phase 7.
- [x] **Phase 5:** "Mercado Fresco Pop" Svelte 5 interface + Tauri v2 (Cooking Mode with `WakeLock`, 3 SVG rings, `GiantTimerRing`) and Typst publishing engine (`interior.pdf` + `cover.pdf` with a `>= 220 DPI` audit, 3 mm bleed and exact spine).
- [x] **Phase 6:** `cocinametu.es` web platform — public website (landing page, E2EE viewer `/s/{id}#key` and family mailbox `/m/{box_id}#pk_hash`) + Desktop Bento private area (`/app`) with post-quantum QR login (`X-Wing` + `Ed25519 + ML-DSA-65`), encrypted differential sync and Docker deployment.
- [x] **Phase 7:** 100% self-hosted family sharing without S3/Cloudflare (`DATA_DIR` + `index.sqlite`), unified `ShareBundleV1` packages, offline `.cocina` files and direct screen-to-screen QR transfer (`COCINA1:`).
- [ ] **Phase 8:** Recipe dictation by voice with on-device transcription, organised by the local engine and designed for older people. It includes help that suggests missing quantities and times and warns about anything inconsistent. Implemented; still to do: the voice test on a real iPhone and a real Android phone, in aeroplane mode.
- [ ] **Phase 9:** Shared mailboxes: recipes the family has in common, with invitation links, people in charge, notices and offline use (`BUZONES_SPEC-en.md`). Implemented; still to do: the test between a real iPhone and a real Android phone.

---

## Specification-Driven Development with AI (`prompts/`)

The [`prompts/`](./prompts/) directory contains the complete **Spec-Driven Development** *playbook* to build, audit or reproduce the project phase by phase (in Spanish):

- [`prompts/README.md`](./prompts/README.md) — Recommended workflow with a clean session per phase, and verification criteria.
- [`prompts/01-phase-1-core-nutrition-nlp.md`](./prompts/01-phase-1-core-nutrition-nlp.md) — Domain, SQLite+FTS5, nutrition seed data and heuristic OCR parser.
- [`prompts/02-phase-2-embeddings-hybrid-search-importer.md`](./prompts/02-phase-2-embeddings-hybrid-search-importer.md) — Local `FLOAT[256]` embeddings (`candle`), RRF hybrid search and `schema.org/Recipe` importer.
- [`prompts/03-phase-3-mobile-native-ai-security.md`](./prompts/03-phase-3-mobile-native-ai-security.md) — `OnDeviceAssistant` orchestrator and Tauri v2 mobile plugins (OCR, the operating system's local AI and biometric security).
- [`prompts/04-phase-4-e2ee-backups-wasm-relay.md`](./prompts/04-phase-4-e2ee-backups-wasm-relay.md) — Hybrid post-quantum E2EE encryption (`X-Wing`, `ML-DSA-65`, `XChaCha20-Poly1305`), `.tar.zst` backups, `wasm-web` and `relay-server`.
- [`prompts/05-phase-5-typst-books-bento-ui.md`](./prompts/05-phase-5-typst-books-bento-ui.md) — `typst` publishing engine (`interior.pdf` + `cover.pdf`) and Svelte 5 Bento Grid interface ([`UI_SPEC.md`](./UI_SPEC-en.md)).
- [`prompts/06-phase-6-plataforma-web-publica-area-privada.md`](./prompts/06-phase-6-plataforma-web-publica-area-privada.md) — `cocinametu.es` web platform (public site + Desktop Bento private area with post-quantum QR login).
- [`prompts/07-phase-7-comparticion-avanzada-autoalojada.md`](./prompts/07-phase-7-comparticion-avanzada-autoalojada.md) — Self-hosted sharing (`SHARING_SPEC.md`), `.cocina` files and direct offline QR transfer.
- [`prompts/08-phase-8-dictado-recetas-voz.md`](./prompts/08-phase-8-dictado-recetas-voz.md) — Recipe dictation by voice: local transcription, normaliser and guided capture.

---

## Contributing

Read [`CONTRIBUTING.md`](./CONTRIBUTING-en.md) and [`AGENTS.md`](./AGENTS-en.md) before opening a pull request.

---

## Privacy

CocinameTu processes recipes, semantic search, nutrition calculations and typesetting on the device itself. This section states explicitly any technical data that may leave the device on each platform. The text for the public is at `/privacidad` and in «Ajustes» (Settings) in the app.

### Data that leaves the device

- **Web and Desktop (Linux, macOS, Windows):** They send no telemetry or diagnostics to third parties. E2EE sharing or sync operations only contact the configured server (`cocinametu.es` or a self-hosted instance), with end-to-end encrypted payloads.
- **iOS:** Native OCR (`VisionKit`) and the system's local model (`FoundationModels`, on compatible devices) run on the device without sending images or recipes.
- **Android (ML Kit Text Recognition):** Text recognition (`com.google.mlkit:text-recognition`) runs on the device, and **the images and the recognised text are not among the data Google states that it collects**. The ML Kit SDK is designed to send **diagnostics and usage analytics** to Google. CocinameTu removes the service that sends them from the manifest (`TransportBackendDiscovery`, in `tauri-plugin-local-ocr`), and the SDK discards them: the Android log shows `Transport backend 'cct' is not registered`. If that service is added again, or a new version of ML Kit uses a different one, the following data would be sent, as detailed on the [official ML Kit data disclosure page for Android](https://developers.google.com/ml-kit/android-data-disclosure):
  - Device information (manufacturer, model, operating system version and build, and available ML hardware accelerators).
  - Package name and app versions.
  - Per-installation identifiers that are not intended to uniquely identify a user or a physical device.
  - Performance metrics (such as latency).
  - API configuration (such as image format and resolution).
  - Event type (feature initialisation, model downloads, detection, resource release).
  - Error codes associated with the events above.

If they were sent, they would have to be declared in the **Data safety** form when publishing on Google Play.

## License

Distributed under the dual licence **[MIT](./LICENSE-MIT) OR [Apache-2.0](./LICENSE-APACHE)**, at your choice. See [`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES-en.md) for the copyright notices and licence texts of the third-party fonts and assets included.
