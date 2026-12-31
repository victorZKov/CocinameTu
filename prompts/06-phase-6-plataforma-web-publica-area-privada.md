# Fase 6 — Plataforma Web `cocinametu.es` (Web Pública + Área Privada con Login QR Post-Cuántico)

Lee `SPEC.md`, `UI_SPEC.md`, `AGENTS.md` y `progress.md`. Las Fases 1 a 5 están completadas y en verde.

Antes de codificar, actualiza `SPEC.md` (añadiendo la sección de Arquitectura Web `cocinametu.es` y Emparejamiento QR Post-Cuántico), `UI_SPEC.md` (layouts responsivos Desktop Bento para web pública y privada) y `progress.md` con las casillas de esta Fase 6.

Implementa la Fase 6 completa respetando **Local-First, Zero-Cloud-AI y Blind Relay**:

1. Protocolo de Autenticación QR Post-Cuántico (`crates/crypto` + `crates/wasm-web` + `crates/relay-server`):
   - El navegador genera en `wasm-web` un par efímero híbrido `X-Wing` (`X25519 + ML-KEM-768`), registra `pk_web` en `POST /v1/qr/session` (en memoria con TTL estricto de 120s y rate-limiting) y escucha eventos en `/v1/qr/session/{id}/stream` (WebSocket o SSE).
   - El QR codifica únicamente `cocinametu://pair?s={session_id}&h={base64url(blake3_256(pk_web))}` para asegurar baja densidad visual y escaneo instantáneo.
   - En la app móvil (`tauri-app`), implementa el flujo "Vincular Web (`cocinametu.es`)": escanea el QR, exige confirmación biométrica (`tauri-plugin-mobile-security`), descarga `pk_web`, verifica `BLAKE3(pk_web) == h`, encapsula una clave de canal `K_sync` de 256 bits con `X-Wing`, firma el emparejamiento con firma híbrida (`Ed25519 + ML-DSA-65`) y transmite el snapshot/delta cifrado con `XChaCha20-Poly1305`.
   - Añade sincronización diferencial cifrada E2EE (`/v1/sync/{channel_id}` con blobs opacos efímeros) y gestión/revocación de navegadores vinculados desde los ajustes del móvil.

2. Parte Pública de `cocinametu.es` (`apps/web-pwa` — rutas públicas):
   - Estética "Mercado Fresco Pop" (Bento Grid responsivo sobre `#FAF8F5` usando `apps/ui-shared`):
     * Landing page `/` en español para `cocinametu.es`: propuesta de valor familiar, escaparate de los 4 pilares (Escaneo IA 100 % Local, Seguridad Post-Cuántica, Libro Impreso con Typst, Copias Soberanas), enlaces de descarga y GitHub Open Source, más tarjeta/modal directo de **"Acceso Familiar QR"** con cuenta atrás de renovación automática del QR.
     * Visor público `/s/{id}#key`: descifra en cliente vía `wasm-web`, permite escalar raciones, ver anillos nutricionales, usar el Modo Cocina con WakeLock o exportar la receta.
     * Buzón colaborativo público `/m/{box_id}#pk_hash`: permite a cualquier familiar escribir o subir una receta con foto y dedicatoria desde su navegador, cifrándola en cliente con `X-Wing` antes de enviarla al buzón del libro familiar.

3. Parte Privada `cocinametu.es/app` (`apps/web-pwa` — workspace autenticado por QR):
   - Layout panorámico Bento de 3 columnas en escritorio/tablet (adaptable a móvil): barra lateral familiar, panel maestro-detalle de recetas (búsqueda local en navegador, anillos de macros, Modo Manos Sucias a pantalla completa) y panel del Estudio del Libro + Buzón Familiar.
   - Almacenamiento local seguro en navegador: opción de "Sesión efímera en RAM" (se destruye con `zeroize` al cerrar) o "Recordar en este equipo" (persistencia cifrada en OPFS/IndexedDB) con botón explícito de cierre y borrado local.

4. Despliegue unificado para `cocinametu.es` y Cierre de Fase 6:
   - Configura `crates/relay-server` para poder servir opcionalmente el build estático de `apps/web-pwa` con cabeceras estrictas de seguridad (`CSP`, `COOP/COEP` si OPFS/Wasm lo requiere, `HSTS`) y deja un `Dockerfile` / `docker-compose.yml` ligero listo para apuntar el dominio `cocinametu.es`.
   - Añade tests end-to-end en Rust verificando: creación de sesión QR -> rechazo si el hash `BLAKE3` de `pk_web` no coincide -> encapsulación `X-Wing` + firma híbrida válida -> transferencia cifrada opaca para el relay -> revocación de sesión.
   - Pasa `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check -p wasm-web --target wasm32-unknown-unknown`, `cargo test --workspace` y el build de frontend (`pnpm build`).
   - Marca `[x]` la Fase 6 en `progress.md`, actualiza `README.md`, haz commit (`feat(phase-6): cocinametu.es public site, private desktop bento app and PQC QR auth`) y `git push`.