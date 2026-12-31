# Prompt Fase 7 — Compartición Familiar Autoalojada, Packs `.cocina` y QR Offline

```text
Lee SPEC.md, UI_SPEC.md, SHARING_SPEC.md, AGENTS.md y progress.md. Las Fases 1 a 6 están completadas.

Tu objetivo en esta sesión es implementar completa la Fase 7 aplicando estrictamente `SHARING_SPEC.md`:

1. Backend 100 % Autoalojado sin Nubes Externas (`crates/relay-server`):
   - Elimina cualquier dependencia o cliente de AWS S3 / Cloudflare R2 (`aws-sdk-s3` o similares) del workspace. Todo debe correr 100 % autoalojado en el disco local del servidor de `cocinametu.es`.
   - Implementa el almacén en disco (`DATA_DIR/shares/` con sharding por prefijo, `DATA_DIR/mailboxes/` e `index.sqlite` local para metadatos opacos) con escritura atómica (`temp` + `rename`), límite de 5 MB por subida, cuota máxima de disco (`MAX_STORAGE_GB`) y tarea periódica cada 6 horas que purgue archivos expirados (`TTL` por defecto 90 días).
   - Añade revocación inmediata `DELETE /v1/share/{id}` verificando `BLAKE3(X-Delete-Secret)` contra el hash guardado al crear el enlace.
   - Añade soporte de vista previa OpenGraph opcional en `GET /s/{id}`: privacidad total por defecto (título genérico) y renderizado de `<meta property="og:title">` únicamente si el emisor activó explícitamente `public_hint_title`.

2. Paquete Unificado `ShareBundleV1` y Canales Offline (`crates/domain`, `crates/crypto`, `crates/sync-backup`, `crates/wasm-web`):
   - Implementa `ShareBundleV1` soportando tanto 1 receta individual como packs de múltiples recetas (`1..N`) con `bundle_title`, atribución opcional `shared_by` y portadas WebP optimizadas.
   - Canal `.cocina`: exportación e importación de archivos offline `.cocina` (`zstd`, con opción de cifrado por contraseña vía `Argon2id` + `XChaCha20-Poly1305`).
   - Canal QR Directo Offline (`COCINA1:`): compresión `zstd` + codificación compacta de recetas de texto (`<= 1.200 bytes`) para transferir de pantalla a pantalla sin internet ni Wi-Fi.

3. Importación Inteligente e Interfaz Bento (`crates/db`, `apps/ui-shared`, `apps/tauri-app`, `apps/web-pwa`):
   - En `crates/db`, implementa el detector de conflictos al importar: ignorar si es idéntica byte a byte, o permitir elegir entre "Guardar como variante familiar", "Actualizar receta existente" o "Cancelar", conservando la insignia de atribución `shared_by`.
   - Implementa en Svelte 5 (siguiendo `UI_SPEC.md` y `SHARING_SPEC.md`) los componentes `ShareSheetBento.svelte` (rejilla Bento 2x2 con Enlace `cocinametu.es`, QR en pantalla, Archivo `.cocina`, Buzón de Libro, switch de vista previa WhatsApp y lista de enlaces activos con botón "Anular enlace") e `ImportBundleModal.svelte` (selección de recetas de un pack y resolución amigable de conflictos).
   - Integra como adaptador recomendado de `PrintProvider` un flujo simple compatible con checkout alojado (tipo Peecho Plug & Print, donde el servidor solo entrega la URL temporal del PDF generado por Typst y redirige al checkout sin almacenar direcciones personales ni requerir Stripe propio), manteniendo siempre prominente la descarga gratuita de los PDFs de imprenta locales.

Cierre de Fase 7:
- Añade tests de integración verificando: subida y escritura atómica en disco -> lectura de OpenGraph con y sin `public_hint_title` -> borrado inmediato con `X-Delete-Secret` (y rechazo con secreto inválido) -> purga automática por TTL -> round-trip offline de un pack de 3 recetas en `.cocina` y de 1 receta por payload QR `COCINA1:` -> detección de conflicto variante vs. duplicado exacto.
- Ejecuta `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check -p wasm-web --target wasm32-unknown-unknown`, `cargo test --workspace` y `pnpm build`.
- Actualiza `SPEC.md` y `README.md` para reflejar la arquitectura 100 % autoalojada sin Cloudflare/S3, marca `[x]` la Fase 7 en `progress.md`, haz commit (`feat(phase-7): self-hosted sharing, .cocina offline bundles and direct QR transfer`) y `git push`.