Lee SPEC.md, AGENTS.md y progress.md. Las Fases 1, 2 y 3 están completadas.

Antes de codificar la Fase 4, aplica esta mejora arquitectónica de Criptografía Post-Cuántica (PQC) actualizando SPEC.md (secciones 1, 3, 6.4 y 7), progress.md y prompts/04-phase-4-e2ee-backups-wasm-relay.md:
- Sustituimos la criptografía asimétrica clásica pura por esquemas Híbridos Post-Cuánticos (PQ/T) 100 % en Rust puro (sin dependencias en C para mantener compatibilidad limpia con `wasm32-unknown-unknown`, iOS y Android).

Implementa ÚNICAMENTE la Fase 4 con este diseño PQC:

1. `crates/crypto` (100 % Rust puro + `zeroize` para limpiar secretos en memoria):
   - Compartición directa por enlace (`#key`): compresión `zstd` + cifrado simétrico cuántico-resistente `XChaCha20-Poly1305` (clave aleatoria de 256 bits codificada en `base64url` para el fragmento `#key`) + integridad `BLAKE3`.
   - Buzón Familiar Colaborativo (KEM Híbrido Post-Cuántico): usa `X-Wing` (`X25519` + `ML-KEM-768` FIPS 203, mediante el crate `x-wing` o composición directa `ml-kem` + `x25519-dalek` + `sha3` según compatibilidad exacta con `wasm32-unknown-unknown`) para encapsular una clave efímera de 256 bits por receta enviada y cifrar el payload con `XChaCha20-Poly1305`.
   - Enlaces cortos verificables para el Buzón: como la clave pública `X-Wing` ocupa 1.216 bytes, el enlace de invitación llevará `https://.../m/{box_id}#{base64url(blake3_256(pubkey))}`. El cliente descarga la clave pública del relay y DEBE verificar su hash `BLAKE3` contra el `#fragment` antes de encapsular (protección anti-MITM sin confiar en el servidor).
   - Firmas digitales híbridas PQ/T: combina `ed25519-dalek` + `ml-dsa` (`ML-DSA-65` FIPS 204) exigiendo que ambas firmas sean válidas al verificar paquetes firmados o emparejamientos.

2. `crates/sync-backup`:
   - Generación y restauración atómica de copias de seguridad `.tar.zst` (snapshot consistente de SQLite + carpeta `media/` deduplicada por `BLAKE3`/`SHA-256`), con opción de cifrado local con clave derivada vía `Argon2id` + `XChaCha20-Poly1305` (256 bits).
   - Exportación/importación a archivo local (compatible con iCloud Drive / Google Drive) y cliente WebDAV / S3 compatible para NAS doméstico o Nextcloud.

3. `crates/wasm-web`:
   - Bindings con `wasm-bindgen` exponiendo en el navegador tanto el descifrado de enlaces `#key` como la verificación `#pk_hash` + encapsulación post-cuántica `X-Wing` (para que un familiar pueda enviar una receta al buzón del libro desde la Web sin instalar la app), validación de `RecipeDocV1` y escalado no lineal.
   - Verifica obligatoriamente que todo el grafo PQC compile limpio para `--target wasm32-unknown-unknown` (configurando `getrandom` con la feature `js` / `wasm_js` donde corresponda).

4. `crates/relay-server`:
   - Micro-servidor ciego en `Axum` compatible con S3/Cloudflare R2 (más backend en disco/memoria para desarrollo local y tests), rate-limiting y endpoints:
     * `POST /v1/share` y `GET /v1/share/{id}`
     * `POST /v1/mailbox` (registra `box_id` y su clave pública `X-Wing` de 1.216 bytes), `GET /v1/mailbox/{box_id}/pubkey` y `POST /v1/mailbox/{box_id}/items`
     * Trait desacoplado `PrintProvider` para `/v1/print/quote` y `/v1/print/checkout`.

5. Cierre de Fase 4:
   - Añade tests end-to-end:
     * Round-trip de enlace `#key` comprobando opacidad en el servidor.
     * Round-trip completo del Buzón Post-Cuántico `X-Wing`, incluyendo un test negativo donde un servidor malicioso intenta sustituir la clave pública y el cliente aborta al fallar el hash `BLAKE3` del `#fragment`.
     * Verificación de firma híbrida `Ed25519 + ML-DSA-65` (fallando si cualquiera de las dos mitades se altera).
     * Backup y restauración `.tar.zst` cifrada con `Argon2id`.
   - Verifica `cargo check -p wasm-web --target wasm32-unknown-unknown`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace`.
   - Marca `[x]` la Fase 4 en `progress.md`, haz commit (`feat(phase-4): hybrid post-quantum E2EE, backups, wasm and blind relay`) y `git push`. No empieces la Fase 5.
