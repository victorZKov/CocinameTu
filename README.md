# CocinameTu

[English version](./README-en.md)

**Recetario familiar y editor de libros de cocina *Local-First & Zero-Cloud-AI*, escrito en Rust y Svelte 5.**  
*Local-First & Zero-Cloud-AI family recipe manager and print-ready cookbook publisher built in Rust & Svelte 5.*

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.92%2B-orange.svg)](./Cargo.toml)

---

## Filosofía / Core Philosophy

**CocinameTu** nace para digitalizar manuscritos culinarios familiares, analizarlos nutricionalmente sin alucinaciones, sugerir adaptaciones gastronómicas, compartirlos con cifrado post-cuántico de extremo a extremo e imprimir libros físicos con calidad editorial **sin depender de APIs de IA en la nube ni pagar tokens**.

1. **Zero-Cloud-AI:** Cero llamadas a OpenAI, Anthropic, Gemini Cloud o LLMs remotos. Todo procesamiento léxico, nutricional, sensorial y semántico ocurre en el dispositivo.
2. **Local-First estricto:** La fuente de verdad es un archivo SQLite local en tu dispositivo (`rusqlite` + FTS5 + `recipes_vec`). Funciona 100 % offline, incluyendo tipografías `.woff2` e iconos SVG empaquetados localmente.
3. **Nutrición y escalado sin alucinaciones:** Ningún modelo generativo hace cuentas nutricionales. La conversión de medidas caseras españolas (*"2 cdas de AOVE"*, *"1/2 vaso de leche"*, *"1 pizca de azafrán"*) a gramos, el cálculo de macros/alérgenos y el escalado no lineal de raciones son 100 % deterministas en Rust.
4. **Degradación elegante:** En dispositivos antiguos o Web sin NPU del sistema operativo, el parser determinista `heuristic-nlp` estructura texto OCR sucio o manuscritos en español directamente a `RecipeDocV1`.
5. **Privacidad E2EE Híbrida Post-Cuántica y edición impresa:** Compartición cifrada en cliente (`XChaCha20-Poly1305` con `#key`), buzón colaborativo post-cuántico `X-Wing` (`X25519` + `ML-KEM-768` FIPS 203) con verificación anti-MITM `#blake3_256(pubkey)`, firmas híbridas `Ed25519 + ML-DSA-65` (FIPS 204) y maquetación local de PDFs listos para imprenta (`typst` + `typst-pdf`).

> **English summary:** CocinameTu is an offline-first, privacy-preserving family recipe manager and print-on-demand cookbook engine written in Rust with a Svelte 5 "Mercado Fresco Pop" Bento UI. All OCR structuring, Spanish household measure conversions, nutritional & allergen rings, non-linear serving scaling, hybrid search, and Typst print-ready PDF typesetting (`interior.pdf` + `cover.pdf`) run 100% locally on-device with zero cloud AI dependencies.

---

## Arquitectura del Monorepo (Cargo + pnpm)

Toda la lógica de negocio, criptografía y maquetación vive en crates de Rust compartidos, mientras que Svelte 5 únicamente renderiza estado y despacha comandos tipados (ver [`SPEC.md`](./SPEC.md) y [`UI_SPEC.md`](./UI_SPEC.md)):

```text
CocinameTu/
├── Cargo.toml                  # Workspace raíz de Rust con dependencias centralizadas
├── package.json                # Workspace raíz de Frontend (pnpm + Svelte 5 + Vite)
├── Dockerfile                  # Imagen unificada multi-stage (web-pwa Wasm + relay-server ciego)
├── docker-compose.yml          # Despliegue autoalojado endurecido para cocinametu.es
├── SPEC.md                     # Especificación arquitectónica Local-First & Zero-Cloud-AI
├── UI_SPEC.md                  # Sistema de diseño visual "Mercado Fresco Pop" (Bento Grid)
├── SHARING_SPEC.md             # Especificación de compartición autoalojada y offline (Fase 7)
├── BUZONES_SPEC.md             # Especificación de los buzones compartidos (Fase 9)
├── AGENTS.md                   # Guardarraíles de ingeniería y calidad
├── progress.md                 # Estado actualizado del roadmap por fases
├── *-en.md                     # Traducción al inglés de los documentos anteriores
├── prompts/                    # Playbook de prompts fase a fase para agentes de IA
├── scripts/
│   └── download-embedding-model.sh # Descarga reproducible de modelos con verificación SHA-256
├── assets/
│   ├── nutrition_seed.sqlite   # Catálogo semilla compacto (163 alimentos + 30 sustituciones)
│   ├── models/manifest.json    # Perfiles y sumas SHA-256 de modelos BERT/MiniLM/E5
│   └── typst_templates/        # Plantillas de imprenta (classic_family, modern_bento, kitchen_coil, cover_spread)
├── apps/
│   ├── ui-shared/              # Componentes Svelte 5 "Mercado Fresco Pop" + fuentes .woff2 offline
│   ├── tauri-app/              # Shell multiplataforma Tauri v2 (Desktop, iOS, Android)
│   │   ├── src-tauri/          # Orquestador Rust e IPC (#[tauri::command])
│   │   └── plugins/
│   │       ├── tauri-plugin-local-ocr/      # VisionKit (Swift) / ML Kit Text v2 (Kotlin) + fallback escritorio
│   │       ├── tauri-plugin-local-ai/       # FoundationModels / Gemini Nano (AICore) + LocalAiOrchestrator
│   │       └── tauri-plugin-mobile-security/# FaceID/BiometricPrompt, WakeLock y menú de enviar (bóveda de claves sin conectar)
│   └── web-pwa/                # Web cocinametu.es (/ portada, /s/#key receta recibida, /app recetario, /tecnico, /privacidad, /aviso-legal)
└── crates/
    ├── domain/                 # RecipeDocV1, validación estricta y escalado no lineal
    ├── db/                     # SQLite (rusqlite bundled), FTS5 sin acentos, índice FLOAT[256] y fusión híbrida RRF
    ├── local-embed/            # Motor Candle en Rust: embeddings normalizados FLOAT[256] + modo ligero offline
    ├── nutrition/              # Conversión de medidas caseras a gramos, macros, alérgenos y variantes
    ├── heuristic-nlp/          # Parser determinista de texto OCR/manuscritos en español (sin LLM)
    ├── importer/               # Extractor HTML schema.org/Recipe (JSON-LD/@graph) + limpiador espacial OCR
    ├── crypto/                 # E2EE Híbrido Post-Cuántico (#key, X-Wing, QR Auth PQC, Ed25519+ML-DSA-65, Argon2id)
    ├── book-engine/            # Curador local, auditoría >= 220 DPI y compilador Typst (interior.pdf + cover.pdf)
    ├── sync-backup/            # Snapshots atómicos .tar.zst deduplicados + cifrado Argon2id + WebDAV + archivos .cocina
    ├── wasm-web/               # Bindings WebAssembly (wasm32-unknown-unknown): QR X-Wing, sync E2EE y guardado en OPFS
    ├── relay-server/           # Servidor ciego Axum con almacén en disco local (/v1/qr, /v1/sync, /v1/share, /v1/mailbox, /v1/print + SPA estática CSP/COOP/COEP)
    └── seed-builder/           # Generador reproducible de nutrition_seed.sqlite, CSV BEDCA/USDA y paquete Wasm PWA
```

---

## Guía de Compilación y Ejecución

### Requisitos
- **Rust** `1.92+` (`rustup target add wasm32-unknown-unknown`, `rustfmt`, `clippy`). No requiere instalar SQLite ni `wasm-bindgen-cli` global en el sistema.
- **Node.js** `22+` y **pnpm** `10+`.
- **Linux (solo para compilar el binario gráfico de escritorio `--features desktop-wry` / CI):** cabeceras de desarrollo de WebKitGTK 4.1 y GTK 3 (`sudo apt-get install -y build-essential pkg-config libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev librsvg2-dev patchelf`).

### 1. Verificación Completa del Núcleo Rust y Frontend

```bash
# Verificar formato, compilación Wasm post-cuántica, linter estricto y tests en Rust
cargo fmt --all -- --check
cargo check --locked -p wasm-web --target wasm32-unknown-unknown
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace

# Instalar dependencias frontend, pasar svelte-check + tsc estricto y empaquetar PWA + Tauri UI
pnpm install
pnpm check
pnpm build
```

### 2. Web PWA (`apps/web-pwa` + `crates/wasm-web`)

```bash
# Compila wasm-web a wasm32-unknown-unknown, genera bindings locales y levanta servidor de desarrollo
pnpm --filter @recetario/web-pwa dev

# Genera el bundle estático de producción 100 % offline en apps/web-pwa/dist/
pnpm --filter @recetario/web-pwa build
```

### 3. Aplicación Nativa de Escritorio, iOS y Android (`apps/tauri-app`)

```bash
# Desarrollo UI rápido con Vite
pnpm --filter @recetario/tauri-app dev

# Compilar app nativa de escritorio con ventana WebView (macOS / Windows / Linux con webkit2gtk)
# Requiere @tauri-apps/cli (`pnpm dlx @tauri-apps/cli build -- --features desktop-wry`)
cd apps/tauri-app && pnpm dlx @tauri-apps/cli dev -- --features desktop-wry

# Inicializar y compilar destinos móviles Tauri v2 (requiere Xcode en macOS / Android SDK+NDK)
cd apps/tauri-app && pnpm dlx @tauri-apps/cli ios init
cd apps/tauri-app && pnpm dlx @tauri-apps/cli android init
```

La app de escritorio crea y abre los enlaces de recetas en `https://cocinametu.es`. Para probar compartir e importar en local, arranca el servidor del apartado 4 y pásale su dirección a la app con `COCINAMETU_RELAY_URL`. Solo se aceptan direcciones `https://` o `http://` de la propia máquina (`127.0.0.1`, `localhost`):

```bash
cd apps/tauri-app && COCINAMETU_RELAY_URL=http://127.0.0.1:8787 pnpm dlx @tauri-apps/cli dev -- --features desktop-wry
```

El archivo `.cocina` y el código QR directo funcionan sin servidor.

#### Lista de comprobación previa a publicación en Android (Google Play)
- Completar el formulario **«Seguridad de los datos» (*Data safety*)** de Google Play después de comprobar en el registro de Android que el SDK de ML Kit Text Recognition sigue sin enviar datos de diagnóstico y uso (véase el apartado [Privacidad](#privacidad)).

### 4. Despliegue Unificado de `cocinametu.es` (`crates/relay-server` + `apps/web-pwa`)

El binario `recetario-relay-server` puede servir tanto la API ciega post-cuántica (`/v1/qr/*`, `/v1/sync/*`, `/v1/share/*`, `/v1/mailbox/*`, `/v1/print/*`) como el bundle estático de `apps/web-pwa/dist` (`/`, `/s/{id}#key`, `/m/{box_id}#pk_hash`, `/app`) con cabeceras `CSP`, `COOP/COEP`, `CORP` y `HSTS`:

```bash
# Ejecución directa local sirviendo estáticos compilados y datos ciegos en disco
pnpm --filter @recetario/web-pwa build
RELAY_STATIC_DIR=apps/web-pwa/dist RELAY_DATA_DIR=/tmp/cocinametu-relay RELAY_BIND_ADDR=127.0.0.1:8787 cargo run --locked -p recetario-relay-server

# La portada descarga la aplicación de Android de ./descargas/cocinametu.apk
# O despliegue contenedorizado endurecido (read-only rootfs, usuario no-root)
docker compose up --build -d
```

El servidor es 100 % autoalojado: guarda los enlaces y buzones cifrados en su propio disco (`RELAY_DATA_DIR`, con `index.sqlite` y `spaces.sqlite`) y no usa Cloudflare R2, S3 ni ningún otro almacenamiento externo. Sin `RELAY_DATA_DIR` guarda todo en memoria y lo pierde al parar. Variables principales:

| Variable | Por defecto | Efecto |
|---|---|---|
| `RELAY_DATA_DIR` (alias `DATA_DIR`) | sin valor: memoria | Carpeta del almacén en disco |
| `MAX_STORAGE_GB` | `20` | Cuota total de disco; al agotarse las subidas reciben `507` |
| `SHARE_TTL_DAYS` | `90` | Caducidad por defecto y máxima de los enlaces (1 a 365 días). También, días sin actividad tras los que se borra un buzón vacío |
| `RELAY_MAX_MAILBOXES` | `10000` | Buzones registrados a la vez; después, los registros nuevos reciben `507` |
| `RELAY_MAX_SPACES` | `10000` | Buzones compartidos abiertos a la vez; después, `507 space_limit_reached` |
| `RELAY_SPACES_PER_IP_PER_DAY` | `20` | Llamadas a `POST /v1/spaces` de cada IP cada 24 horas, creen o no el buzón; después, `429 space_create_rate_limited`. La cuenta vuelve a empezar al reiniciar el servidor |
| `RELAY_SPACE_MAX_MEMBERS` | `50` | Miembros de cada buzón compartido, de 1 a 50; después, `507 space_members_full` |
| `RELAY_SPACE_MAX_RECIPES` | `500` | Recetas de cada buzón compartido, sin contar las retiradas; después, `507 space_recipes_full` |
| `RELAY_SPACE_MAX_MB` | `500` | MiB de cada buzón compartido entre recetas y apuntes; después, `507 space_full` |
| `RELAY_SPACE_MAX_REQUESTS` | `20` | Peticiones de entrada sin contestar de cada buzón compartido; después, `507 space_requests_full` |
| `RELAY_SPACE_MAX_EVENTS` | `4900` | Apuntes del registro de cada buzón compartido, de 1 a 4900; después, `507 space_events_full`. Las bajas, el cambio de clave y el cierre se admiten hasta 5.000 |
| `RELAY_SPACES_MAX_STORAGE_GB` | `10` | Disco para todos los buzones compartidos; admite decimales. Después, `507 space_storage_full`. Lo que ocupan cuenta también para `MAX_STORAGE_GB` |
| `RELAY_PUBLIC_BASE_URL` | `https://cocinametu.es` | Origen público de las URL temporales de PDF |
| `PRINT_CHECKOUT_BASE_URL` | — | Activa el checkout alojado de imprenta |
| `RELAY_TRUSTED_PROXY_HOPS` | `0` | Número de proxies inversos propios delante del servidor (ver abajo) |
| `RELAY_HSTS_INCLUDE_SUBDOMAINS` | sin valor | Con `1` o `true`, la cabecera `Strict-Transport-Security` incluye `includeSubDomains` |
| `RELAY_HSTS_PRELOAD` | sin valor | Con `1` o `true`, la cabecera incluye `preload`; necesita la variable anterior |
| `RELAY_HEADER_READ_TIMEOUT_SECS` | `10` | Plazo para recibir las cabeceras de una petición; también cierra las conexiones sin uso |
| `RELAY_BODY_IDLE_TIMEOUT_SECS` | `30` | Tiempo máximo sin recibir datos del cuerpo de una petición (`408`) |
| `RELAY_REQUEST_TIMEOUT_SECS` | `120` | Tiempo máximo hasta que el servidor empieza a responder (`408`) |
| `RELAY_MAX_CONNECTIONS` | `1024` | Conexiones atendidas a la vez |

El límite de peticiones se aplica por dirección IP. Con `RELAY_TRUSTED_PROXY_HOPS=0` el servidor usa la dirección de la conexión e ignora `X-Forwarded-For`, que es lo correcto cuando recibe las conexiones directamente. Detrás de proxies inversos propios hay que indicar cuántos son: con `1` (el valor de `docker-compose.yml`) el servidor toma el último valor de `X-Forwarded-For`; con `2`, el penúltimo, y el proxy más cercano al servidor debe conservar la cabecera que recibe del anterior (en Caddy, `trusted_proxies`). Un número menor que el real hace que todos los visitantes compartan un mismo límite; uno mayor permite a un visitante elegir la dirección con la que se le cuenta. La lista completa de variables, el contrato HTTP y lo pendiente están en [`SHARING_SPEC.md`](./SHARING_SPEC.md).

`docker-compose.yml` acota los recursos del contenedor `cocinametu-web` con `mem_limit: 1g`, `memswap_limit: 1g` (sin swap adicional más allá de 1 GiB de RAM) y `pids_limit: 256`. Ajusta estas tres claves en `docker-compose.yml` según la memoria disponible y la carga esperada de la máquina anfitriona.

---

## Estado del Roadmap

Consulta el desglose detallado en [`progress.md`](./progress.md):

- [x] **Fase 0:** Inicialización limpia del workspace, higiene Open Source y CI en runner local.
- [x] **Fase 1:** Dominio (`RecipeDocV1`), escalado no lineal, SQLite + FTS5 sin tildes, catálogo nutricional español/mediterráneo, motor nutricional determinista y parser OCR `heuristic-nlp` validado contra 20 recetas caseras reales.
- [x] **Fase 2:** Embeddings semánticos locales (`candle` 256d + `recipes_vec` + fusión RRF) e importador Web `schema.org/Recipe` + limpiador OCR.
- [x] **Fase 3:** Plugins móviles Tauri v2 de OCR nativo, IA local del SO con orquestador de fallback a Rust, identificación biométrica + `WakeLock`. La bóveda de claves del plugin de seguridad no está conectada a la app.
- [x] **Fase 4:** Cifrado E2EE Híbrido Post-Cuántico (`XChaCha20-Poly1305`, `X-Wing`, `Ed25519 + ML-DSA-65`), snapshots `.tar.zst` (`Argon2id`) / WebDAV, `wasm-web` y `relay-server` ciego en Axum. El cliente S3 de esta fase se retiró en la Fase 7.
- [x] **Fase 5:** Interfaz Svelte 5 "Mercado Fresco Pop" + Tauri v2 (Modo Cocina con `WakeLock`, 3 anillos SVG, `GiantTimerRing`) y motor editorial Typst (`interior.pdf` + `cover.pdf` con auditoría `>= 220 DPI`, sangrado 3 mm y lomo exacto).
- [x] **Fase 6:** Plataforma web `cocinametu.es` — web pública (landing, visor E2EE `/s/{id}#key` y buzón familiar `/m/{box_id}#pk_hash`) + área privada Desktop Bento (`/app`) con login QR post-cuántico (`X-Wing` + `Ed25519 + ML-DSA-65`), sincronización diferencial cifrada y despliegue Docker.
- [x] **Fase 7:** Compartición familiar 100 % autoalojada sin S3/Cloudflare (`DATA_DIR` + `index.sqlite`), paquetes unificados `ShareBundleV1`, archivos offline `.cocina` y transferencia QR directa de pantalla a pantalla (`COCINA1:`).
- [ ] **Fase 8:** Dictado de recetas por voz con transcripción en el dispositivo y ordenación con el motor local, pensado para personas mayores. Incluye una ayuda que propone las cantidades y los tiempos que faltan y avisa de lo que no cuadra. Implementado; falta la prueba con voz en un iPhone y un Android reales, en modo avión.
- [ ] **Fase 9:** Buzones compartidos: recetas comunes de la familia, con invitación por enlace, personas encargadas, avisos y uso sin conexión (`BUZONES_SPEC.md`). Implementado; falta la prueba entre un iPhone y un Android reales.

---

## Desarrollo Guiado por Especificación con IA (`prompts/`)

El directorio [`prompts/`](./prompts/) incluye el *playbook* completo de **Spec-Driven Development** para construir, auditar o reproducir el proyecto fase por fase:

- [`prompts/README.md`](./prompts/README.md) — Flujo recomendado de sesión limpia por fase y criterios de verificación.
- [`prompts/01-phase-1-core-nutrition-nlp.md`](./prompts/01-phase-1-core-nutrition-nlp.md) — Dominio, SQLite+FTS5, semilla nutricional y parser heurístico OCR.
- [`prompts/02-phase-2-embeddings-hybrid-search-importer.md`](./prompts/02-phase-2-embeddings-hybrid-search-importer.md) — Embeddings locales `FLOAT[256]` (`candle`), búsqueda híbrida RRF e importador `schema.org/Recipe`.
- [`prompts/03-phase-3-mobile-native-ai-security.md`](./prompts/03-phase-3-mobile-native-ai-security.md) — Orquestador `OnDeviceAssistant` y plugins móviles Tauri v2 (OCR, IA local del SO y seguridad biométrica).
- [`prompts/04-phase-4-e2ee-backups-wasm-relay.md`](./prompts/04-phase-4-e2ee-backups-wasm-relay.md) — Cifrado E2EE híbrido post-cuántico (`X-Wing`, `ML-DSA-65`, `XChaCha20-Poly1305`), backups `.tar.zst`, `wasm-web` y `relay-server`.
- [`prompts/05-phase-5-typst-books-bento-ui.md`](./prompts/05-phase-5-typst-books-bento-ui.md) — Motor editorial `typst` (`interior.pdf` + `cover.pdf`) e interfaz Bento Grid Svelte 5 ([`UI_SPEC.md`](./UI_SPEC.md)).
- [`prompts/06-phase-6-plataforma-web-publica-area-privada.md`](./prompts/06-phase-6-plataforma-web-publica-area-privada.md) — Plataforma web `cocinametu.es` (sitio público + área privada Desktop Bento con login QR post-cuántico).
- [`prompts/07-phase-7-comparticion-avanzada-autoalojada.md`](./prompts/07-phase-7-comparticion-avanzada-autoalojada.md) — Compartición autoalojada (`SHARING_SPEC.md`), archivos `.cocina` y transferencia QR directa offline.
- [`prompts/08-phase-8-dictado-recetas-voz.md`](./prompts/08-phase-8-dictado-recetas-voz.md) — Dictado de recetas por voz: transcripción local, normalizador y captura guiada.

---

## Contribuir / Contributing

Lee [`CONTRIBUTING.md`](./CONTRIBUTING.md) y [`AGENTS.md`](./AGENTS.md) antes de abrir un Pull Request.

---

## Privacidad

CocinameTu procesa las recetas, la búsqueda semántica, el cálculo nutricional y la maquetación en el propio dispositivo. Este apartado recoge de forma explícita cualquier dato técnico que pueda salir del dispositivo según la plataforma. El texto para el público está en `/privacidad` y en «Ajustes» de la aplicación.

### Datos que salen del dispositivo

- **Web y Escritorio (Linux, macOS, Windows):** No envían telemetría ni datos de diagnóstico a terceros. Las operaciones de compartición o sincronización E2EE únicamente contactan con el servidor configurado (`cocinametu.es` o instancia autoalojada) con cargas cifradas de extremo a extremo.
- **iOS:** El OCR nativo (`VisionKit`) y el modelo local del sistema (`FoundationModels`, en dispositivos compatibles) se ejecutan en el dispositivo sin envío de imágenes ni recetas.
- **Android (ML Kit Text Recognition):** El reconocimiento de texto (`com.google.mlkit:text-recognition`) se realiza en el dispositivo y **las imágenes y el texto reconocido no figuran entre los datos que Google declara recoger**. El SDK de ML Kit está preparado para enviar a Google **datos de diagnóstico y uso** (*diagnostics and usage analytics*). CocinameTu quita del manifiesto el servicio que los envía (`TransportBackendDiscovery`, en `tauri-plugin-local-ocr`), y el SDK los descarta: en el registro de Android aparece `Transport backend 'cct' is not registered`. Si se vuelve a añadir ese servicio, o una versión nueva de ML Kit usa otro, se enviarían los datos siguientes, detallados en la [página oficial de divulgación de datos de ML Kit para Android](https://developers.google.com/ml-kit/android-data-disclosure):
  - Información del dispositivo (fabricante, modelo, versión y compilación del sistema operativo y aceleradores de hardware ML disponibles).
  - Nombre del paquete y versiones de la aplicación.
  - Identificadores por instalación no destinados a identificar de forma única a un usuario ni a un dispositivo físico.
  - Métricas de rendimiento (como la latencia).
  - Configuración de la API (como formato y resolución de la imagen).
  - Tipo de evento (inicializaciones de funciones, descargas de modelos, detección, liberación de recursos).
  - Códigos de error asociados a los eventos anteriores.

Si se enviaran, al publicar en Google Play habría que declararlos en el formulario **«Seguridad de los datos» (*Data safety*)**.

## Licencia / License

Distribuido bajo doble licencia **[MIT](./LICENSE-MIT) OR [Apache-2.0](./LICENSE-APACHE)**, a tu elección. Consulta [`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md) para los avisos de copyright y textos de licencia de las tipografías y activos de terceros incluidos.
