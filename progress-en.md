# Roadmap & Implementation Progress (`progress.md`)

> English translation of [`progress.md`](./progress.md). If they differ, the Spanish version applies.

This document reflects the real state of implementation against [`SPEC.md`](./SPEC-en.md) §9.

| Phase | Scope | Crates / Modules | Status | Verification |
| :--- | :--- | :--- | :---: | :--- |
| **Phase 0** | Clean workspace initialisation, Open Source hygiene and local CI | `Cargo.toml`, `.github/workflows/ci.yml` | ✅ Completed | `cargo fmt`, `clippy -D warnings`, `cargo test` |
| **Phase 1** | Domain, Spanish/Mediterranean nutritional catalogue, SQLite+FTS5, deterministic nutrition and heuristic OCR parser | `crates/domain`, `crates/db`, `crates/nutrition`, `crates/heuristic-nlp`, `crates/seed-builder` | ✅ Completed | 12 tests green, incl. E2E suite of 20 real home recipes (100 % nutritional coverage) |
| **Phase 2** | Local hybrid search (`DeterministicEmbedder` `FLOAT[256]` active in the app + `recipes_vec` + RRF fusion; `CandleBertEmbedder` available in the crate, not connected) and `schema.org/Recipe` Web importer | `crates/local-embed`, `crates/importer`, `crates/db` | ✅ Completed | 21 tests green (`< 50 ms` in the ignored latency test `hybrid_search_latency_budget` on an unloaded development machine + HTML/OCR suite) |
| **Phase 3** | Tauri v2 mobile plugins for native OCR, OS LLM (`FoundationModels` / `Gemini Nano`) with fallback to Rust, and biometric identification (the plugin's key vault is not connected to the app) | `tauri-plugin-local-ocr`, `tauri-plugin-local-ai`, `tauri-plugin-mobile-security` | ✅ Completed | 27 tests green (`OnDeviceAssistant` contract, lossless degradation and mobile/desktop plugins) |
| **Phase 4** | Post-Quantum Hybrid E2EE Encryption (`XChaCha20-Poly1305`, `X-Wing`, `Ed25519+ML-DSA-65`), `.tar.zst` backups (`Argon2id`) + WebDAV (the S3 client was removed in Phase 7), `wasm-web` and blind relay in Axum | `crates/crypto`, `crates/sync-backup`, `crates/wasm-web`, `crates/relay-server` | ✅ Completed | 36 tests green (E2EE `#key`, anti-MITM `X-Wing` mailbox, PQ/T signatures, encrypted backup and `wasm32` target) |
| **Phase 5** | Svelte 5 + Tauri v2 interface (Cooking Mode) and Typst publishing engine (`interior.pdf` + `cover.pdf`) | `apps/ui-shared`, `apps/tauri-app`, `apps/web-pwa`, `crates/book-engine` | ✅ Completed | 38 Rust tests + `svelte-check`/`tsc` + `pnpm build` green (`< 0.7 s` for a book of 15 recipes with exact bleed and spine) |
| **Phase 6** | Web platform `cocinametu.es` (public website + Desktop Bento private area `/app` with post-quantum QR login and E2EE sync) | `apps/web-pwa`, `apps/tauri-app`, `crates/crypto`, `crates/wasm-web`, `crates/relay-server` | ✅ Completed | 42 Rust tests + `svelte-check`/`tsc` + `pnpm build` green (anti-MITM PQC QR, SSE, E2EE sync, revocation and `CSP`/`COOP`/`COEP`) |
| **Phase 7** | 100 % self-hosted sharing (on-disk storage with quota and expiry), `ShareBundleV1` package, revocable links, `.cocina` file, direct QR and import with duplicate detection | `crates/relay-server`, `crates/domain`, `crates/crypto`, `crates/db`, `crates/sync-backup`, `crates/wasm-web`, `apps/ui-shared`, `apps/tauri-app`, `apps/web-pwa` | ✅ Completed | 103 Rust tests + `svelte-check`/`tsc` + `pnpm build` green (two devices against the server on a local port; channels without a server). `docker build` not verified |

---

### Latency measurement (opt-in tests with `--ignored`)
Wall-clock time assertions are not run by default in `cargo test --workspace`, to avoid false positives on runners with shared load. To reproduce the figure of `< 50 ms` for RRF hybrid search on an unloaded development machine (initially verified on Apple Silicon / local Linux development hardware):

```bash
cargo test -p recetario-importer --test hybrid_rrf_search_suite hybrid_search_latency_budget -- --ignored --nocapture
```

## Detailed Checklist by Phase

### Phase 0 — Initialisation & Open Source Hygiene
- [x] Root Cargo workspace with centralised `[workspace.dependencies]`.
- [x] `.gitignore` hardened against secrets, temporary DBs and heavy models (`*.safetensors`, `*.onnx`).
- [x] Dual licence `MIT OR Apache-2.0`, `README.md`, `CONTRIBUTING.md` and CI on a local Ubuntu runner.

### Phase 1 — Domain, Nutritional Catalogue and Heuristic Parser
- [x] `crates/domain`: `RecipeDocV1`, strict invariant validation, UUIDv7 and non-linear scaling engine (`Linear`, `SublinearSpice`, `Leavening`, `FixedFrying`).
- [x] `crates/db`: Complete SQLite schema with `rusqlite` (`bundled`), transactional read/write, soft-delete and accent-insensitive FTS5 lexical search (`unicode61 remove_diacritics 2`).
- [x] `crates/seed-builder` and `assets/nutrition_seed.sqlite`: Reproducible seed with 163 Mediterranean/Spanish foods, 30 rules in `culinary_substitutions` and CSV importer for BEDCA/USDA.
- [x] `crates/nutrition`: Deterministic conversion of Spanish household measures to grams, exact sum of macros/allergens per portion, `confidence_coverage` and culinary suggestions with percentage attribution.
- [x] `crates/heuristic-nlp`: Deterministic parser for Spanish OCR/handwritten text (without LLM), validated with an E2E suite of 20 real recipes.

### Phase 2 — Local Hybrid Search and Web Importer
- [x] `crates/local-embed`: Generation of normalised `FLOAT[256]` vectors using `DeterministicEmbedder` (term hashing + culinary concept groups, the only engine connected in the app) and `CandleBertEmbedder` (`candle`, implemented in the crate together with the SHA-256 download script in `assets/models/`, but not connected to the app start-up).
- [x] `crates/db`: Vector indexing (`FLOAT[256]`), deterministic extractor of explicit natural-language filters (maximum time, flavour/spiciness, category, dietary exclusions) and RRF (`Reciprocal Rank Fusion`) hybrid fusion with `recipes_fts` in `< 50 ms`.
- [x] `crates/importer`: HTML extractor of `application/ld+json` (`schema.org/Recipe`, including `@graph`, arrays, ISO-8601 `PT...` durations and HTML entities) into `RecipeDocV1` without AI + OCR output cleaner.
- [x] Integration test suite for HTML import (several real blog formats) and offline RRF hybrid search by conceptual clusters.

### Phase 3 — Native AI and Security Mobile Plugins
- [x] `tauri-plugin-local-ocr`: Native OCR (`VisionKit` in Swift / `ML Kit Text Recognition v2` in Kotlin) connected through `cmd_recognize_photo` with spatial blocks, integration test with a simulated engine and honest degradation on desktop (`NativeImageOcrUnavailableOnDesktop` → paste text or import URL/HTML).
- [x] `tauri-plugin-local-ai`: `OnDeviceAssistant` contract, `LocalAiOrchestrator` orchestrator with automatic degradation to `heuristic-nlp` / `nutrition`, `FoundationModels` bridge (iOS) and Android `Gemini Nano (AICore)` stub (returns `available: false` / `not_implemented` until ML Kit GenAI is integrated), together with tests of the `Available`, `BatteryQuotaExceeded`, `ContextWindowExceeded`, `SchemaValidationFailed` and `Unavailable` states.
- [x] `tauri-plugin-mobile-security`: Identification with face, fingerprint or passcode (app lock), keeping the screen on in Cooking Mode and the send menu are connected to the app. Not tested on a real phone.
- [ ] `tauri-plugin-mobile-security`: Keychain (iOS) / AndroidKeyStore (Android) key vault. The plugin implements it, but the app does not use it: the mailbox key is stored in SQLite.

### Phase 4 — Post-Quantum Hybrid E2EE Encryption, Backups, WebAssembly and Blind Relay
- [x] `crates/crypto`: 100 % pure Rust E2EE with `zeroize` — `#key` links (`zstd` + `BLAKE3` + `XChaCha20-Poly1305`), collaborative `X-Wing` mailbox (`X25519` + `ML-KEM-768` FIPS 203) with anti-MITM verification `#blake3_256(pubkey)`, hybrid `Ed25519` + `ML-DSA-65` (FIPS 204) signatures and `Argon2id` derivation.
- [x] `crates/sync-backup`: Atomic `.tar.zst` snapshots (consistent SQLite + `media/` deduplicated by hash), optional encryption with `Argon2id` + `XChaCha20-Poly1305`, local export and WebDAV client. The S3-compatible client of this phase was removed in Phase 7.
- [x] `crates/wasm-web`: `wasm-bindgen` bindings that compile cleanly on `wasm32-unknown-unknown` (`#key` decryption, `#pk_hash` verification + `X-Wing` encapsulation, `RecipeDocV1` validation and non-linear scaling).
- [x] `crates/relay-server`: Blind micro-server in `Axum` with rate limiting, in-memory or on-disk storage (the S3 storage of this phase was removed in Phase 7), `/v1/share` and `/v1/mailbox` endpoints (`pubkey` + `items`) and `PrintProvider` trait (`/v1/print/quote`, `/v1/print/checkout`).

### Phase 5 — Svelte 5 + Tauri v2 Interface and Typst Publishing Engine
- [x] `crates/book-engine`: Local deterministic curator + compact `OnDeviceAssistant` batches, `typst` templates in `assets/typst_templates/`, DPI audit (`>= 220 DPI`), dynamic spine calculation and dual compilation of `interior.pdf` (3 mm bleed, dynamic gutter, TOC and index by ingredient) and `cover.pdf`.
- [x] `apps/ui-shared`, `apps/tauri-app` and `apps/web-pwa`: "Mercado Fresco Pop" Bento system, 100 % offline (local `.woff2` fonts), 4 complete views (`HomeBentoView`, `RecipeDetailView` with 3 SVG rings, `ActiveCookingView` with `GiantTimerRing` and `WakeLock`, `BookStudioView` + `BackupPanel`), IPC commands in `src-tauri` and WebAssembly integration with `crates/wasm-web`.

### Phase 6 — Web Platform `cocinametu.es` (Public Website + Private Area with Post-Quantum QR Login)
- [x] Post-quantum QR authentication protocol (ephemeral `X-Wing` in `wasm-web`, compact QR `cocinametu://pair?s={id}&h={blake3}&c={secreto}`, approval encrypted with a key derived from the QR secret `c`, which the relay does not receive, hybrid `Ed25519 + ML-DSA-65` signature and differential E2EE sync `/v1/sync/{channel_id}`).
- [x] Confirmation before linking a browser: the phone asks for face, fingerprint or passcode; the desktop asks on screen.
- [ ] Test that confirmation on a real iPhone and a real Android: the request appears and, on cancelling it, nothing is linked.
- [x] Public website `cocinametu.es` (`apps/web-pwa`): "Mercado Fresco Pop" landing page with Family QR Access, E2EE viewer `/s/{id}#key` and collaborative mailbox `/m/{box_id}#pk_hash` with a form for writing and sending a recipe (tested with app 1.0.2 on the Android emulator: creating the mailbox, sending from the page and collecting).
- [x] Private area `cocinametu.es/app`: 3-column Desktop Bento workspace (local recipe collection, Messy Hands Mode and Book Studio) with an ephemeral session in RAM (`zeroize`) or local storage in OPFS/IndexedDB (with no protection against whoever uses the same browser; the link with the phone is not saved).
- [x] Unified deployment in `crates/relay-server` (static files + `CSP`/`COOP`/`COEP`/`HSTS` headers), `Dockerfile` / `docker-compose.yml` and E2E tests of QR pairing, anti-MITM and revocation.

### Phase 7: Advanced Self-Hosted & Offline Sharing (`SHARING_SPEC.md`)
- [x] Complete removal of S3/Cloudflare R2 dependencies in `crates/relay-server` -> atomic storage 100 % on local disk (`DATA_DIR` + `index.sqlite` + TTL purge + quotas)
- [x] Unified `ShareBundleV1` package (1..N recipes), revocation with `X-Delete-Secret` and optional user-controlled OpenGraph for WhatsApp/Telegram
- [x] 100 % offline channels: export/import of `.cocina` files and direct screen-to-screen QR code (`COCINA1:`)
- [x] Smart resolution of duplicates/variants in `crates/db` + UI components `ShareSheetBento.svelte` and `ImportBundleModal.svelte`

Pending after Phase 7 (details in `SHARING_SPEC.md`):
- Reading the QR code with the camera: only where the web engine offers `BarcodeDetector` (Android and Chromium browsers). iOS and macOS lack a native reader.
- Print shop with hosted checkout: the server has the adapter and the PDF endpoints, but the app still uses the local estimator and the contract with a real provider is not verified.
- `.cocina` files do not open with a double click: you have to use «Importar recetas» (Import recipes).
- On the web, the list of active links is lost on reloading the page.
- `docker build` has not been run after the changes to the `Dockerfile`.
- OCR on Android (`APP-27`): ML Kit is kept, with its sending of diagnostics to Google disabled in the `tauri-plugin-local-ocr` manifest. This has to be checked again when ML Kit is updated.

### Interface redesign for people with no experience (`UI_SPEC.md` §1, §3, §4 and §6)
- [x] App and website rebuilt: one primary button per screen, plain vocabulary, the phone's "back", large text
- [x] Writing a recipe through questions, correcting it and deleting it; photos saved to disk; timer with sound and vibration
- [x] Start-up assistant, without sample recipes, and lock with the phone's fingerprint, face or passcode
- [x] Quantities recalculated in the ingredient sentence and in the steps when the number of people changes
- [x] Front page geared to installing the app, and technical information in `/tecnico`
- [x] Legal notice (`/aviso-legal`) and privacy (`/privacidad` and «Ajustes» (Settings)), with the retention period of shares checked by a test
- [x] WCAG 2.2 AA accessibility audit of the app, the website and the book PDF, with its 105 issues resolved (`UI_SPEC.md` §5.2)
- [x] Connecting a computer by typing a code, without using the camera (`SPEC.md` §10, point 2 bis)
- [ ] Review on a real iPhone and Android: connecting with the typed code, VoiceOver and TalkBack, large system text, status bar icons and app switcher
- [ ] Run the book PDFs through an external PDF/UA validator
- [ ] Publication on Google Play and App Store (afterwards, put the addresses in `apps/web-pwa/src/appLinks.ts`)

Hidden because it did not work: print price and backup to a NAS.
Collaborative family mailbox (`APP-26`): the native app persists in SQLite the private 32-byte `X-Wing` seed and the confirmation `owner_token`, protects already created mailboxes against repeated registrations or network failures, collects and decrypts paginated shares without blocking on unreadable envelopes, and confirms deletion on the server after saving or discarding each recipe.
Two-way synchronisation with linked browsers (`/v1/sync/{channel_id}`): the phone publishes differential deltas (additions, edits, imports and deletions, with a persistent queue in SQLite in case of network outages) and downloads the additions and edits made on the web without silently overwriting conflicts. What is deleted on the web is not deleted on the phone.
Linked browsers, with the channel key and the revocation secret, are stored in SQLite: after closing the app they are still in the list and can be revoked. A browser is marked as revoked only when the server confirms it; until then it remains pending revocation, without synchronising, and the revocation is retried. Showing that state in the interface list is still missing.

### Phase 8: Recipe Dictation by Voice (`SPEC.md` §6.6, `UI_SPEC.md` §7)
- [x] `SourceType::VoiceDictation`, transcription types and recoverable dictation draft in `crates/domain` and `crates/db`
- [x] `heuristic-nlp::dictation` normaliser (spoken numbers, filler words, self-corrections, steps) with a suite of at least 15 transcriptions
- [x] `tauri-plugin-local-speech` (iOS, Android and simulated on desktop) with on-device-only transcription (compiled on both platforms; the test with voice on a phone is the last checkbox)
- [x] Ordering by sections in Rust and marking of data that was not said (without LLM)
- [x] `DictateRecipe.svelte` (guided, continuous and review) and `VoiceButton.svelte` in the writing and correcting fields
- [x] Help to complete the recipe (`heuristic-nlp::review`, `RecipeHelp.svelte`): usual quantities, times and temperatures, ordering of the text and notices, on mobile and web (`SPEC.md` §6.7, `UI_SPEC.md` §8)
- [ ] Test in aeroplane mode on a real iPhone and Android

### Phase 9: Shared Mailboxes (`BUZONES_SPEC.md`)
- [x] `crates/crypto`: signed membership log, epoch keys, invitation, request and signed recipes
- [x] `crates/relay-server`: `/v1/spaces` routes, limits and permissions
- [x] `crates/db` and `apps/tauri-app`: tables, synchronisation, offline work and read-only recipes from other people
- [x] `apps/ui-shared`: mailboxes, people, invitation, mark and filter in the list, and Notices
- [x] `/b/{id}` page and links that open the app on Android and iPhone
- [x] Picking up what was still waiting in the Phase 7 mailboxes, and privacy text
- [ ] Test between a real iPhone and a real Android phone
