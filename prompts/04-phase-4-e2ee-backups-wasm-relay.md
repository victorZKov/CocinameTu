# Prompt Fase 4 — Cifrado E2EE, Copias Soberanas, WebAssembly y Relay Ciego

```text
Lee SPEC.md, AGENTS.md y progress.md. Las Fases 1, 2 y 3 están completadas.

Implementa ÚNICAMENTE la Fase 4 de SPEC.md:

1. `crates/crypto`:
   - Cifrado autenticado `XChaCha20-Poly1305` + compresión `zstd` para empaquetar recetas compartidas generando la clave efímera codificada en `base64url` para el fragmento `#key` de la URL (invisible para el servidor).
   - Cifrado asimétrico (ej. clave pública de buzón X25519) para el "Buzón Familiar Colaborativo" donde varios familiares envían recetas al organizador de un libro sin que el servidor pueda leerlas.

2. `crates/sync-backup`:
   - Generación y restauración atómica de copias de seguridad `.tar.zst` (snapshot consistente de SQLite + carpeta `media/` deduplicada por SHA-256).
   - Exportación/importación a archivo local (compatible con iCloud Drive / Google Drive) y cliente WebDAV / S3 compatible para NAS doméstico o Nextcloud.

3. `crates/wasm-web`:
   - Bindings con `wasm-bindgen` exponiendo en el navegador el descifrado de enlaces `#key`, validación de `RecipeDocV1` y escalado no lineal de ingredientes. Verifica que compile limpio para `--target wasm32-unknown-unknown`.

4. `crates/relay-server`:
   - Micro-servidor ciego en `Axum` compatible con S3/Cloudflare R2 (más backend en disco/memoria para desarrollo local y tests), rate-limiting, endpoints `/v1/share`, `/v1/mailbox/{box_id}` y trait desacoplado `PrintProvider` para `/v1/print/quote` y `/v1/print/checkout`.

5. Cierre de Fase 4:
   - Añade tests end-to-end: subida al relay -> descarga -> verificación de opacidad sin `#key` -> descifrado íntegro, más test round-trip de backup `.tar.zst` y restauración en una base de datos limpia.
   - Verifica `cargo check -p wasm-web --target wasm32-unknown-unknown`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace`.
   - Marca `[x]` la Fase 4 en `progress.md`, haz commit (`feat(phase-4): ...`) y `git push` si aplica. No empieces la Fase 5.
```
