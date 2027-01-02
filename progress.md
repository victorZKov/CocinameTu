# Roadmap & Implementation Progress (`progress.md`)

Este documento refleja el estado real de implementación frente a [`SPEC.md`](./SPEC.md) §9.

| Fase | Alcance | Crates / Módulos | Estado | Verificación |
| :--- | :--- | :--- | :---: | :--- |
| **Fase 0** | Inicialización limpia del workspace, higiene Open Source y CI local | `Cargo.toml`, `.github/workflows/ci.yml` | ✅ Completada | `cargo fmt`, `clippy -D warnings`, `cargo test` |
| **Fase 1** | Dominio, catálogo nutricional español/mediterráneo, SQLite+FTS5, nutrición determinista y parser OCR heurístico | `crates/domain`, `crates/db`, `crates/nutrition`, `crates/heuristic-nlp`, `crates/seed-builder` | ✅ Completada | 12 tests en verde, incl. suite E2E de 20 recetas caseras reales (100 % cobertura nutricional) |
| **Fase 2** | Búsqueda híbrida local (`DeterministicEmbedder` `FLOAT[256]` activo en la app + `recipes_vec` + fusión RRF; `CandleBertEmbedder` disponible en el crate sin conectar) e importador Web `schema.org/Recipe` | `crates/local-embed`, `crates/importer`, `crates/db` | ✅ Completada | 21 tests en verde (`< 50 ms` en test ignorado de latencia `hybrid_search_latency_budget` sobre máquina de desarrollo sin carga + suite HTML/OCR) |
| **Fase 3** | Plugins móviles Tauri v2 de OCR nativo, LLM del SO (`FoundationModels` / `Gemini Nano`) con fallback a Rust y identificación biométrica (la bóveda de claves del plugin no está conectada a la app) | `tauri-plugin-local-ocr`, `tauri-plugin-local-ai`, `tauri-plugin-mobile-security` | ✅ Completada | 27 tests en verde (contrato `OnDeviceAssistant`, degradación sin pérdida y plugins móviles/desktop) |
| **Fase 4** | Cifrado E2EE Híbrido Post-Cuántico (`XChaCha20-Poly1305`, `X-Wing`, `Ed25519+ML-DSA-65`), backups `.tar.zst` (`Argon2id`) + WebDAV (el cliente S3 se retiró en la Fase 7), `wasm-web` y relay ciego en Axum | `crates/crypto`, `crates/sync-backup`, `crates/wasm-web`, `crates/relay-server` | ✅ Completada | 36 tests en verde (E2EE `#key`, buzón `X-Wing` anti-MITM, firmas PQ/T, backup cifrado y target `wasm32`) |
| **Fase 5** | Interfaz Svelte 5 + Tauri v2 (Modo Cocina) y motor editorial Typst (`interior.pdf` + `cover.pdf`) | `apps/ui-shared`, `apps/tauri-app`, `apps/web-pwa`, `crates/book-engine` | ✅ Completada | 38 tests Rust + `svelte-check`/`tsc` + `pnpm build` en verde (`< 0.7 s` libro de 15 recetas con sangrado y lomo exactos) |
| **Fase 6** | Plataforma web `cocinametu.es` (web pública + área privada Desktop Bento `/app` con login QR post-cuántico y sync E2EE) | `apps/web-pwa`, `apps/tauri-app`, `crates/crypto`, `crates/wasm-web`, `crates/relay-server` | ✅ Completada | 42 tests Rust + `svelte-check`/`tsc` + `pnpm build` en verde (QR PQC anti-MITM, SSE, sync E2EE, revocación y `CSP`/`COOP`/`COEP`) |
| **Fase 7** | Compartición 100 % autoalojada (almacén en disco con cuota y caducidad), paquete `ShareBundleV1`, enlaces anulables, archivo `.cocina`, QR directo e importación con detección de duplicados | `crates/relay-server`, `crates/domain`, `crates/crypto`, `crates/db`, `crates/sync-backup`, `crates/wasm-web`, `apps/ui-shared`, `apps/tauri-app`, `apps/web-pwa` | ✅ Completada | 103 tests Rust + `svelte-check`/`tsc` + `pnpm build` en verde (dos dispositivos contra el servidor en un puerto local; canales sin servidor). `docker build` sin verificar |

---

### Medición de latencia (tests opt-in con `--ignored`)
Las aserciones de tiempo de reloj real no se ejecutan en `cargo test --workspace` por defecto para evitar falsos positivos en runners con carga compartida. Para reproducir la cifra de `< 50 ms` de búsqueda híbrida RRF en una máquina de desarrollo sin carga (verificada inicialmente en equipo de desarrollo Apple Silicon / Linux local):

```bash
cargo test -p recetario-importer --test hybrid_rrf_search_suite hybrid_search_latency_budget -- --ignored --nocapture
```

## Checklist Detallado por Fase

### Fase 0 — Inicialización & Higiene Open Source
- [x] Workspace raíz de Cargo con `[workspace.dependencies]` centralizadas.
- [x] `.gitignore` reforzado contra secretos, DBs temporales y modelos pesados (`*.safetensors`, `*.onnx`).
- [x] Doble licencia `MIT OR Apache-2.0`, `README.md`, `CONTRIBUTING.md` y CI en runner local Ubuntu.

### Fase 1 — Dominio, Catálogo Nutricional y Parser Heurístico
- [x] `crates/domain`: `RecipeDocV1`, validación estricta de invariantes, UUIDv7 y motor de escalado no lineal (`Linear`, `SublinearSpice`, `Leavening`, `FixedFrying`).
- [x] `crates/db`: Esquema SQLite completo con `rusqlite` (`bundled`), escritura/lectura transaccional, soft-delete y búsqueda léxica FTS5 sin acentos (`unicode61 remove_diacritics 2`).
- [x] `crates/seed-builder` y `assets/nutrition_seed.sqlite`: Semilla reproducible con 163 alimentos mediterráneos/españoles, 30 reglas en `culinary_substitutions` e importador CSV para BEDCA/USDA.
- [x] `crates/nutrition`: Conversión determinista de medidas caseras españolas a gramos, suma exacta de macros/alérgenos por ración, `confidence_coverage` y sugerencias culinarias con atribución porcentual.
- [x] `crates/heuristic-nlp`: Parser determinista de texto OCR/manuscritos en español (sin LLM) validado con suite E2E de 20 recetas reales.

### Fase 2 — Búsqueda Híbrida Local e Importador Web
- [x] `crates/local-embed`: Generación de vectores normalizados `FLOAT[256]` mediante `DeterministicEmbedder` (hash de términos + grupos conceptuales culinarios, único motor conectado en la app) y `CandleBertEmbedder` (`candle`, implementado en el crate junto al script de descarga SHA-256 en `assets/models/`, pero no conectado al arranque de la app).
- [x] `crates/db`: Indexación vectorial (`FLOAT[256]`), extractor determinista de filtros explícitos en lenguaje natural (tiempo máximo, sabor/picante, categoría, exclusiones dietéticas) y fusión híbrida RRF (`Reciprocal Rank Fusion`) con `recipes_fts` en `< 50 ms`.
- [x] `crates/importer`: Extractor HTML de `application/ld+json` (`schema.org/Recipe`, incluyendo `@graph`, arrays, duraciones ISO-8601 `PT...` y entidades HTML) hacia `RecipeDocV1` sin IA + limpiador de salida OCR.
- [x] Suite de tests de integración para importación HTML (varios formatos reales de blogs) y búsqueda híbrida RRF por clústeres conceptuales offline.

### Fase 3 — Plugins Móviles de IA Nativa y Seguridad
- [x] `tauri-plugin-local-ocr`: OCR nativo (`VisionKit` en Swift / `ML Kit Text Recognition v2` en Kotlin) conectado mediante `cmd_recognize_photo` con bloques espaciales, prueba de integración con motor simulado y degradación honesta en escritorio (`NativeImageOcrUnavailableOnDesktop` → pegar texto o importar URL/HTML).
- [x] `tauri-plugin-local-ai`: Contrato `OnDeviceAssistant`, orquestador `LocalAiOrchestrator` con degradación automática a `heuristic-nlp` / `nutrition`, puente `FoundationModels` (iOS) y stub Android `Gemini Nano (AICore)` (devuelve `available: false` / `not_implemented` hasta integrar ML Kit GenAI), junto con tests de los estados `Available`, `BatteryQuotaExceeded`, `ContextWindowExceeded`, `SchemaValidationFailed` y `Unavailable`.
- [x] `tauri-plugin-mobile-security`: Conectados a la app la identificación con cara, huella o código (cierre de la aplicación), la pantalla encendida del Modo Cocina y el menú para enviar. Sin probar en un teléfono real.
- [ ] `tauri-plugin-mobile-security`: Bóveda de claves Keychain (iOS) / AndroidKeyStore (Android). El plugin la implementa, pero la app no la usa: la clave del buzón se guarda en SQLite.

### Fase 4 — Cifrado E2EE Híbrido Post-Cuántico, Backups, WebAssembly y Relay Ciego
- [x] `crates/crypto`: E2EE 100 % en Rust puro con `zeroize` — enlaces `#key` (`zstd` + `BLAKE3` + `XChaCha20-Poly1305`), buzón colaborativo `X-Wing` (`X25519` + `ML-KEM-768` FIPS 203) con verificación anti-MITM `#blake3_256(pubkey)`, firmas híbridas `Ed25519` + `ML-DSA-65` (FIPS 204) y derivación `Argon2id`.
- [x] `crates/sync-backup`: Snapshots atómicos `.tar.zst` (SQLite consistente + `media/` deduplicada por hash), cifrado opcional con `Argon2id` + `XChaCha20-Poly1305`, exportación local y cliente WebDAV. El cliente S3 compatible de esta fase se retiró en la Fase 7.
- [x] `crates/wasm-web`: Bindings `wasm-bindgen` compilables limpio en `wasm32-unknown-unknown` (descifrado `#key`, verificación `#pk_hash` + encapsulación `X-Wing`, validación `RecipeDocV1` y escalado no lineal).
- [x] `crates/relay-server`: Micro-servidor ciego en `Axum` con rate-limiting, almacenamiento en memoria o disco (el almacenamiento S3 de esta fase se retiró en la Fase 7), endpoints `/v1/share`, `/v1/mailbox` (`pubkey` + `items`) y trait `PrintProvider` (`/v1/print/quote`, `/v1/print/checkout`).

### Fase 5 — Interfaz Svelte 5 + Tauri v2 y Motor Editorial Typst
- [x] `crates/book-engine`: Curador local determinista + lotes compactos `OnDeviceAssistant`, plantillas `typst` en `assets/typst_templates/`, auditoría de DPI (`>= 220 DPI`), cálculo dinámico de lomo y compilación dual de `interior.pdf` (sangrado 3 mm, gutter dinámico, TOC e índice por ingrediente) y `cover.pdf`.
- [x] `apps/ui-shared`, `apps/tauri-app` y `apps/web-pwa`: Sistema Bento "Mercado Fresco Pop" 100 % offline (fuentes `.woff2` locales), 4 vistas completas (`HomeBentoView`, `RecipeDetailView` con 3 anillos SVG, `ActiveCookingView` con `GiantTimerRing` y `WakeLock`, `BookStudioView` + `BackupPanel`), comandos IPC en `src-tauri` e integración WebAssembly con `crates/wasm-web`.

### Fase 6 — Plataforma Web `cocinametu.es` (Web Pública + Área Privada con Login QR Post-Cuántico)
- [x] Protocolo de autenticación QR post-cuántico (`X-Wing` efímero en `wasm-web`, QR compacto `cocinametu://pair?s={id}&h={blake3}&c={secreto}`, aprobación cifrada con una clave derivada del secreto `c` del QR, que el relay no recibe, firma híbrida `Ed25519 + ML-DSA-65` y sincronización diferencial E2EE `/v1/sync/{channel_id}`).
- [x] Confirmación antes de vincular un navegador: el móvil pide cara, huella o código; el escritorio pregunta en pantalla.
- [ ] Probar esa confirmación en un iPhone y en un Android reales: sale la petición y, al cancelarla, no se vincula nada.
- [x] Web pública `cocinametu.es` (`apps/web-pwa`): landing "Mercado Fresco Pop" con Acceso Familiar QR, visor E2EE `/s/{id}#key` y buzón colaborativo `/m/{box_id}#pk_hash` con formulario para escribir y enviar una receta (probado con la app 1.0.2 en el emulador de Android: crear el buzón, enviar desde la página y recoger).
- [x] Área privada `cocinametu.es/app`: workspace Desktop Bento de 3 columnas (recetario local, Modo Manos Sucias y Estudio del Libro) con sesión efímera en RAM (`zeroize`) o guardado local en OPFS/IndexedDB (sin protección frente a quien use el mismo navegador; la vinculación con el móvil no se guarda).
- [x] Despliegue unificado en `crates/relay-server` (estáticos + cabeceras `CSP`/`COOP`/`COEP`/`HSTS`), `Dockerfile` / `docker-compose.yml` y tests E2E de emparejamiento QR, anti-MITM y revocación.

### Fase 7: Compartición Avanzada Autoalojada & Offline (`SHARING_SPEC.md`)
- [x] Purga completa de dependencias S3/Cloudflare R2 en `crates/relay-server` -> almacenamiento atómico 100 % en disco local (`DATA_DIR` + `index.sqlite` + purga TTL + cuotas)
- [x] Paquete unificado `ShareBundleV1` (1..N recetas), revocación con `X-Delete-Secret` y OpenGraph opcional controlado por el usuario para WhatsApp/Telegram
- [x] Canales 100 % offline: exportación/importación de archivos `.cocina` y código QR directo de pantalla a pantalla (`COCINA1:`)
- [x] Resolución inteligente de duplicados/variantes en `crates/db` + componentes UI `ShareSheetBento.svelte` e `ImportBundleModal.svelte`

Pendiente tras la Fase 7 (detalle en `SHARING_SPEC.md`):
- Lectura del código QR con cámara: solo donde el motor web ofrece `BarcodeDetector` (Android y navegadores Chromium). En iOS y macOS falta un lector nativo.
- Imprenta con checkout alojado: el servidor tiene el adaptador y los endpoints de PDF, pero la app sigue usando el estimador local y el contrato con un proveedor real está sin verificar.
- Los archivos `.cocina` no se abren con doble clic: hay que usar «Importar recetas».
- En la web, la lista de enlaces activos se pierde al recargar la página.
- `docker build` no se ha ejecutado tras los cambios del `Dockerfile`.
- OCR en Android (`APP-27`): se mantiene ML Kit con su envío de diagnóstico a Google desactivado en el manifiesto de `tauri-plugin-local-ocr`. Hay que volver a comprobarlo al actualizar ML Kit.

### Rediseño de la interfaz para gente sin experiencia (`UI_SPEC.md` §1, §3, §4 y §6)
- [x] Aplicación y web rehechas: un botón principal por pantalla, vocabulario llano, «atrás» del móvil, letra grande
- [x] Escribir una receta por preguntas, corregirla y borrarla; fotos guardadas en disco; reloj con sonido y vibración
- [x] Asistente de inicio, sin recetas de ejemplo, y cierre con huella, cara o código del móvil
- [x] Cantidades recalculadas en la frase del ingrediente y en los pasos al cambiar de personas
- [x] Portada orientada a instalar la aplicación e información técnica en `/tecnico`
- [x] Aviso legal (`/aviso-legal`) y privacidad (`/privacidad` y «Ajustes»), con el plazo de los envíos comprobado por un test
- [x] Auditoría de accesibilidad WCAG 2.2 AA de la aplicación, la web y el PDF del libro, con sus 105 incidencias resueltas (`UI_SPEC.md` §5.2)
- [x] Conectar un ordenador escribiendo un código, sin usar la cámara (`SPEC.md` §10, punto 2 bis)
- [ ] Repasar en un iPhone y un Android reales: conectar con el código escrito, VoiceOver y TalkBack, letra del sistema grande, iconos de la barra de estado y selector de aplicaciones
- [ ] Pasar los PDF del libro por un validador PDF/UA externo
- [ ] Publicación en Google Play y App Store (después, poner las direcciones en `apps/web-pwa/src/appLinks.ts`)

Ocultado porque no funcionaba: precio de imprenta y copia en un NAS.
Buzón familiar colaborativo (`APP-26`): la app nativa persiste en SQLite la semilla privada `X-Wing` de 32 bytes y el `owner_token` de confirmación, protege los buzones ya creados frente a registros repetidos o fallos de red, recoge y descifra los envíos paginados sin bloquear ante sobres ilegibles, y confirma el borrado en el servidor tras guardar o descartar cada receta.
Sincronización bidireccional con navegadores vinculados (`/v1/sync/{channel_id}`): el móvil publica deltas diferenciales (altas, ediciones, importaciones y borrados con cola persistente en SQLite ante caídas de red) y descarga las altas y ediciones hechas en la web sin sobrescribir conflictos en silencio. Lo que se borra en la web no se borra en el móvil.
Los navegadores vinculados, con la clave del canal y el secreto de revocación, se guardan en SQLite: después de cerrar la app siguen en la lista y se pueden revocar. Un navegador se marca como revocado solo cuando el servidor lo confirma; hasta entonces queda pendiente de anular, sin sincronizar, y la anulación se reintenta. Falta mostrar ese estado en la lista de la interfaz.

### Fase 8: Dictado de Recetas por Voz (`SPEC.md` §6.6, `UI_SPEC.md` §7)
- [x] `SourceType::VoiceDictation`, tipos de transcripción y borrador de dictado recuperable en `crates/domain` y `crates/db`
- [x] Normalizador `heuristic-nlp::dictation` (números hablados, muletillas, rectificaciones, pasos) con suite de al menos 15 transcripciones
- [x] `tauri-plugin-local-speech` (iOS, Android y simulado en escritorio) con transcripción solo en el dispositivo (compilado en las dos plataformas; la prueba con voz en un móvil es la última casilla)
- [x] Ordenación por secciones en Rust y marcado de datos no dichos (sin LLM)
- [x] `DictateRecipe.svelte` (guiado, de corrido y revisión) y `VoiceButton.svelte` en las casillas de escribir y corregir
- [x] Ayuda para completar la receta (`heuristic-nlp::review`, `RecipeHelp.svelte`): cantidades, tiempos y temperaturas habituales, orden del texto y avisos, en móvil y web (`SPEC.md` §6.7, `UI_SPEC.md` §8)
- [ ] Prueba en modo avión en iPhone y Android reales

### Fase 9: Buzones Compartidos (`BUZONES_SPEC.md`)
- [x] `crates/crypto`: registro de miembros firmado, claves de época, invitación, petición y recetas firmadas
- [x] `crates/relay-server`: rutas `/v1/spaces`, topes y permisos
- [x] `crates/db` y `apps/tauri-app`: tablas, sincronización, trabajo sin conexión y recetas ajenas de solo lectura
- [x] `apps/ui-shared`: buzones, personas, invitación, marca y filtro en la lista, y Avisos
- [x] Página `/b/{id}` y enlaces que abren la app en Android y iPhone
- [x] Recoger los envíos pendientes de los buzones de la Fase 7 y texto de privacidad
- [ ] Prueba entre un iPhone y un Android reales
