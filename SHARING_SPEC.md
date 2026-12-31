# SHARING_SPEC.md — Especificación de Compartición Familiar (100 % Autoalojada & Offline)

Este documento define el modelo funcional, criptográfico, de almacenamiento y de interfaz para compartir recetas y recetarios en `cocinametu.es`, eliminando cualquier dependencia de nubes externas (sin AWS S3 ni Cloudflare R2).

---

## 1. Principios de Compartición
1. **100 % Autoalojado en `cocinametu.es`:** El binario `crates/relay-server` almacena los paquetes cifrados directamente en el sistema de archivos local del servidor (`DATA_DIR/shares/` y `DATA_DIR/mailboxes/`), con escritura atómica (`temp file` + `rename`) y limpieza automática de archivos caducados.
2. **Privacidad E2EE por defecto:** El servidor solo ve bytes opacos cifrados con `XChaCha20-Poly1305` (enlaces directos) o `X-Wing` híbrido post-cuántico (buzones colaborativos).
3. **Resiliencia Offline:** Toda receta o pack debe poder compartirse también sin tocar internet (mediante archivo `.cocina` o código QR directo de pantalla a pantalla).

---

## 2. Formato Unificado de Paquete (`ShareBundleV1`)

Tanto los enlaces web como los archivos `.cocina` empaquetan la misma estructura serializada en JSON, comprimida con `zstd` (nivel 3):

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareBundleV1 {
    pub bundle_version: u8,              // 1
    pub bundle_title: Option<String>,    // Ej: "Tápers rápidos para la uni" o None si es 1 receta
    pub shared_by: Option<String>,       // Ej: "Abuela Lola" o "Mamá" (opcional, elegido al compartir)
    pub exported_at: i64,                // Unix timestamp UTC
    pub recipes: Vec<SharedRecipeEntry>, // Soporta desde 1 receta suelta hasta un pack de N recetas
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedRecipeEntry {
    pub doc: RecipeDocV1,
    pub cover_webp: Option<Vec<u8>>,     // Foto optimizada en cliente (máx. 1000px lado mayor, WebP q=75, <= 220 KB)
}
```

---

## 3. Los 4 Canales de Compartición

### Canal A: Enlace Web Cifrado (`https://cocinametu.es/s/{id}#{key}`)
* **Flujo en cliente:**
  1. Empaqueta `ShareBundleV1` -> comprime con `zstd` -> genera clave aleatoria `K` (256 bits) -> cifra con `XChaCha20-Poly1305`.
  2. Genera también un `delete_secret` aleatorio (32 bytes); guarda `delete_secret` en el SQLite local del emisor y envía al servidor únicamente `BLAKE3(delete_secret)`.
  3. Sube el blob a `POST https://cocinametu.es/v1/share`.
* **Vista previa opcional en WhatsApp / Telegram (OpenGraph controlado por el usuario):**
  * **Por defecto (Privacidad máxima):** El servidor no recibe metadatos en claro y renderiza etiquetas OpenGraph genéricas: *"Te han compartido una receta familiar privada en CocinameTu.es"*.
  * **Opcional (Switch en UI: *"Mostrar título del plato en la vista previa del mensaje"*):** El cliente envía únicamente `public_hint_title` (máx. 70 caracteres, ej. *"Croquetas de la Abuela — 4 raciones"*) y el servidor lo inyecta en `<meta property="og:title">` al servir `GET /s/{id}`, manteniendo ingredientes, pasos, trucos y fotos cifrados de extremo a extremo.
* **Caducidad y Revocación:**
  * `TTL` por defecto: **90 días** (configurable por el servidor, máx. 5 MB por paquete).
  * El emisor puede pulsar **"Anular enlace"** en su móvil en cualquier momento: la app envía `DELETE /v1/share/{id}` con la cabecera `X-Delete-Secret` -> el servidor verifica `BLAKE3(secret)` y borra el archivo del disco al instante.

### Canal B: Archivo Offline `.cocina` (AirDrop, WhatsApp adjunto, Email, USB)
* Exporta el `ShareBundleV1` comprimido con `zstd` (en claro para máxima compatibilidad futura, o protegido con contraseña opcional vía `Argon2id` + `XChaCha20-Poly1305`) con extensión **`.cocina`** y MIME `application/vnd.cocinametu.bundle`.
* Funciona 100 % sin conexión y sigue siendo válido dentro de 20 años aunque el servidor web no exista.

### Canal C: Código QR Directo Offline (Pantalla a Pantalla en la Cocina)
* Para compartir una receta al instante en una comida familiar sin cobertura ni Wi-Fi:
  * Toma `RecipeDocV1` (sin imagen binaria, solo texto estructurado), lo comprime con `zstd` y lo codifica en Base45/Base64url con prefijo `COCINA1:`.
  * Si el resultado es `<= 1.200 bytes` (cubre la gran mayoría de recetas completas), muestra el QR directamente en pantalla para que el otro móvil lo escanee con la cámara integrada de la app y la guarde offline al vuelo.

### Canal D: Buzón Familiar Colaborativo (`https://cocinametu.es/m/{box_id}#{pk_hash}`)
* Usa encapsulación híbrida post-cuántica **`X-Wing` (`X25519 + ML-KEM-768`)** verificando `BLAKE3(pubkey) == pk_hash`.
* Los envíos recibidos se guardan como archivos individuales en `DATA_DIR/mailboxes/{box_id}/{item_id}.bin` hasta que el móvil organizador los descarga, los descifra localmente y confirma su recepción para limpiar el buzón del servidor.

---

## 4. Almacenamiento Local en el Servidor (`crates/relay-server`)

Se elimina por completo `aws-sdk-s3` / Cloudflare R2. El almacenamiento se gestiona en disco local del propio host de `cocinametu.es`:

* **Estructura en disco (`DATA_DIR`, ej. `/var/lib/cocinametu`):**
  ```text
  /var/lib/cocinametu/
  ├── index.sqlite           # Solo metadatos opacos: id, tamaño, expires_at, delete_hash, og_title opcional
  ├── shares/
  │   └── ab/ab83f9...bin    # Sharding por 2 primeros caracteres para rendimiento en ext4/xfs
  └── mailboxes/
      └── {box_id}/
          ├── pubkey.bin     # Clave pública X-Wing (1.216 bytes)
          └── items/*.bin    # Recetas cifradas pendientes de recoger
  ```
* **Protección del servidor propio (Anti-abuso):**
  * Límite estricto de cuerpo HTTP (`DefaultBodyLimit::max(5 * 1024 * 1024)` en `Axum`).
  * Cuota máxima total de disco configurable por variable de entorno (`MAX_STORAGE_GB=20`); si se alcanza, rechaza nuevas subidas o purga los enlaces más próximos a expirar.
  * Rate-limiting por IP (`tower-governor`) en endpoints `POST` para evitar que un bot llene el disco.
  * Tarea periódica (`tokio::time::interval` cada 6 horas) que elimina de disco y de `index.sqlite` todo registro con `expires_at < now`.
  * Cabeceras HTTP `Cache-Control: public, max-age=86400, immutable` en `GET /v1/share/{id}` para que el propio Nginx/Caddy sirva descargas repetidas de un grupo familiar grande sin carga.

---

## 5. Lógica de Importación y Duplicados en Cliente (`crates/db`)

Al abrir un enlace `/s/{id}#key`, escanear un QR `COCINA1:` o abrir un archivo `.cocina`:
1. Muestra vista previa limpia del plato o lista de selección si es un pack de varias recetas (con botón *"Guardar todas"* o selección individual).
2. Si existe `shared_by`, añade automáticamente la atribución familiar (ej. insignia *"De: Abuela Lola"*).
3. **Resolución de conflictos (si `recipe.id` o un `slug + título` idéntico ya existe en el SQLite local):**
   * Si el contenido es idéntico byte a byte: ignora silenciosamente (*"Ya tienes esta receta al día"*).
   * Si tiene cambios (ej. alguien ajustó cantidades o añadió una nota nueva): muestra 3 opciones claras en un toque:
     1. **Guardar como variante familiar** (conserva tu receta intacta y añade la nueva vinculada).
     2. **Actualizar mi receta** (sustituye guardando copia previa en historial).
     3. **Cancelar**.

---

## 6. Componentes UI en Estilo "Mercado Fresco Pop" (`UI_SPEC.md`)

1. **`ShareSheetBento.svelte` (Cajón inferior al pulsar Compartir):**
   * Campo opcional rápido: *"¿Quién la comparte?"* (ej. `Víctor` / `Familia García`) + switch *"Mostrar nombre del plato en WhatsApp"*.
   * Rejilla Bento 2x2 de canales:
     * Tarjeta Mandarina (`--color-tangerine-light`): **Enlace Familiar (`cocinametu.es`)** -> copia enlace o abre menú nativo de compartir del móvil.
     * Tarjeta Menta (`--color-mint-light`): **Código QR en Pantalla** -> muestra QR instantáneo offline.
     * Tarjeta Azafrán (`--color-saffron-light`): **Archivo `.cocina`** -> guarda/envía archivo offline eterno.
     * Tarjeta Frambuesa (`--color-berry-light`): **Enviar a un Libro Colaborativo** -> pega código de buzón familiar.
   * Lista compacta debajo si la receta ya tiene enlaces activos con botón *"Anular enlace"*.
2. **`ImportBundleModal.svelte`:**
   * Tarjeta de bienvenida festiva al recibir recetas: *"¡Te han pasado 3 recetas de Mamá!"*, previsualización de fotos/anillos nutricionales y selector de conflicto amigable si alguna ya estaba en casa.