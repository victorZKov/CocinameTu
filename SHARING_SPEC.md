# SHARING_SPEC.md — Especificación de Compartición Familiar (100 % Autoalojada & Offline)

Este documento define el modelo funcional, criptográfico, de almacenamiento y de interfaz para compartir recetas y recetarios en `cocinametu.es`, eliminando cualquier dependencia de nubes externas (sin AWS S3 ni Cloudflare R2).

---

## 1. Principios de Compartición
1. **100 % Autoalojado en `cocinametu.es`:** El binario `crates/relay-server` almacena los paquetes cifrados directamente en el sistema de archivos local del servidor (`DATA_DIR/shares/` y `DATA_DIR/mailboxes/`), con escritura atómica (`temp file` + `rename`) y limpieza automática de archivos caducados.
2. **Privacidad E2EE por defecto:** El servidor solo ve bytes opacos cifrados con `XChaCha20-Poly1305` (enlaces directos) o `X-Wing` híbrido post-cuántico (buzones colaborativos).
3. **Resiliencia Offline:** Toda receta o pack debe poder compartirse también sin tocar internet (mediante archivo `.cocina` o código QR directo de pantalla a pantalla).

---
* **Peticiones de la app al servidor:** la app nativa solo envía peticiones a un origen `https://`, o `http://` con `127.0.0.1`, `localhost` o `[::1]` (pruebas en la misma máquina). Todas usan el mismo cliente: 25 segundos de tiempo máximo, sin seguir redirecciones (una respuesta `3xx` se trata como fallo del servidor) y con tope de tamaño al leer cada respuesta. Esto incluye la vinculación de un navegador por QR y su revocación: el secreto de revocación no se envía a un origen no admitido.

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

**Portadas.** La interfaz reduce la foto con `canvas` antes de enviarla (`apps/ui-shared/src/sharePhoto.ts`): lado mayor de 1000 px y calidad 0,75; si aún supera 220 KB, baja calidad y tamaño. Sale en WebP donde el motor web sabe codificarlo y en JPEG en WebKit (macOS e iOS), que no codifica WebP desde `canvas`. Rust decide el formato por la firma de los bytes, no por el tipo declarado, y solo acepta WebP o JPEG de hasta 220 KB (`cover_bytes_from_data_url`). Un paquete recibido con otro contenido en `cover_webp` se muestra sin foto.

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
* **Contrato HTTP (`crates/relay-server`):**

  | Petición | Respuesta |
  |---|---|
  | `POST /v1/share?delete_hash=&ttl_seconds=` con cuerpo `multipart/form-data` (`blob` cifrado y campo de texto opcional `public_hint_title`). También acepta el formato previo `application/octet-stream` con `?public_hint_title=` en la consulta; si llegan ambos títulos, prevalece el del cuerpo | `201 { id, size_bytes, expires_at_unix, revocable, public_hint_title }`. Errores: `400`, `413` (más de 5 MB), `429` (más de 30 subidas por minuto desde una IP) y `507` (cuota de disco agotada) |
  | `GET /v1/share/{id}` | `200` con el paquete y `Cache-Control: no-store`; `404` si no existe, caducó o se anuló |
  | `DELETE /v1/share/{id}` con `X-Delete-Secret` | `204`; `403` si el secreto no coincide o el enlace se creó sin `delete_hash`; `404` |
  | `GET /s/{id}` | HTML de la web con las etiquetas OpenGraph. Nunca responde `404`, para no revelar si un identificador existe |

  * `id` son 128 bits aleatorios en hexadecimal (32 caracteres). `delete_hash` y `X-Delete-Secret` van en `base64url`. Todos los parámetros son opcionales; `ttl_seconds` se recorta al intervalo entre 60 segundos y `SHARE_TTL_DAYS`.
  * El cliente guarda cada enlace creado en la tabla `share_links` de su SQLite (identificador, enlace completo, recetas incluidas, secreto de borrado y caducidad) para listarlo y anularlo después.

### Canal B: Archivo Offline `.cocina` (AirDrop, WhatsApp adjunto, Email, USB)
* Exporta el `ShareBundleV1` comprimido con `zstd` (en claro para máxima compatibilidad futura, o protegido con contraseña opcional vía `Argon2id` + `XChaCha20-Poly1305`) con extensión **`.cocina`** y MIME `application/vnd.cocinametu.bundle`.
* Un `.cocina` con contraseña lleva en su cabecera los parámetros de Argon2id. Al abrirlo solo se admiten entre 8 MiB y 128 MiB de memoria, de 1 a 6 iteraciones y de 1 a 4 hilos; la app escribe 64 MiB, 3 iteraciones y 1 hilo. Un archivo con otros valores se rechaza sin derivar la clave (`unsupported_backup_params`).
* Funciona 100 % sin conexión y sigue siendo válido dentro de 20 años aunque el servidor web no exista.

### Canal C: Código QR Directo Offline (Pantalla a Pantalla en la Cocina)
* Para compartir una receta al instante en una comida familiar sin cobertura ni Wi-Fi:
  * Toma `RecipeDocV1` (solo texto, sin foto), lo escribe en un formato posicional compacto, lo comprime con `zstd` y lo codifica en `base64url` con prefijo `COCINA1:`.
  * Si el resultado es `<= 1.200 bytes`, muestra el QR en pantalla para que el otro dispositivo lo lea con la cámara desde «Importar recetas» y guarde la receta sin conexión. Si no cabe, la interfaz ofrece el enlace o el archivo.
* **Formato posicional (versión 1).** JSON de arrays sin nombres de campo: `[versión, título, nota, raciones, min_preparación, min_cocción, dificultad, categoría, [6 sabores], [ingredientes], [pasos], remitente]`. Cada ingrediente es `[texto, alimento_canónico, cantidad, unidad, gramos, modo_escalado, opcional]` y cada paso `[instrucción, segundos_temporizador, temperatura]`. Los enumerados viajan como números.
* **Sin identificadores.** El QR no lleva `id` de receta ni de ingredientes, porque un UUID apenas se comprime. El receptor genera identificadores nuevos y reconoce la receta por `slug` + título y por contenido (§5), de modo que leer dos veces el mismo código no duplica la receta.
* **Capacidad medida** con las recetas de prueba de `crates/crypto` (texto completo del QR, con remitente):

  | Ingredientes / pasos | App nativa (`zstd` nivel 19) | Navegador (`ruzstd`) |
  |---|---|---|
  | 4 / 3 | 652 bytes | 968 bytes |
  | 6 / 4 | 814 bytes | 1.192 bytes |
  | 8 / 5 | 922 bytes | 1.400 bytes, no cabe |
  | 10 / 6 | 1.063 bytes | 1.590 bytes, no cabe |
  | 12 / 8 | 1.284 bytes, no cabe | 1.488 bytes, no cabe |

  Con el formato inicial (JSON con nombres de campo e identificadores) la receta de 6 ingredientes y 4 pasos no cabía ni en la app nativa.
* **Limitaciones.**
  * En el navegador el paquete se comprime con el codificador `zstd` en Rust puro (`ruzstd`), que comprime menos: desde la web cabe como mucho una receta de unos 6 ingredientes y 4 pasos. La app nativa lee los códigos creados en el navegador y al revés.
  * La lectura con cámara usa la API `BarcodeDetector` del motor web. Donde no existe (WebKit en iOS y macOS) el botón «Escanear un código» no se muestra; el lector nativo queda pendiente junto con las apps móviles.

### Canal D: Buzón Familiar Colaborativo (`https://cocinametu.es/m/{box_id}#{pk_hash}`)
* Usa encapsulación híbrida post-cuántica **`X-Wing` (`X25519 + ML-KEM-768`)** verificando `BLAKE3(pubkey) == pk_hash`.
* Los envíos recibidos se guardan como archivos individuales en `DATA_DIR/mailboxes/{box_id}/items/{item_id}.bin` hasta que el móvil organizador los descarga, los descifra localmente y confirma su recepción para limpiar el buzón del servidor.
* **Token del organizador.** Quien crea el buzón genera un secreto aleatorio de 32 bytes y envía en el registro `owner_token_hash_b64 = base64url(BLAKE3(owner_token))`. Sin ese campo `POST /v1/mailbox` responde `400 missing_owner_token_hash`. Repetir el registro no cambia la huella guardada. Listar, descargar y borrar sobres exige el secreto en `X-Delete-Secret`; el servidor compara su huella en tiempo constante. Depositar un sobre y descargar la clave pública no exigen credenciales.
* **Buzones sin huella.** Los registrados por versiones anteriores sin `owner_token_hash_b64` siguen aceptando depósitos y entregando la clave pública, pero responden `403` al listado, la descarga y el borrado de sobres. Los sobres se borran al caducar, y el buzón, cuando queda sin sobres y sin actividad durante el plazo indicado abajo.
* **Recogida de sobres.** `GET /v1/mailbox/{box_id}/items` (con `X-Delete-Secret`; `403 invalid_delete_secret` si falta o no coincide) devuelve una página de metadatos (`item_id`, `size_bytes`, `created_at_unix`, `expires_at_unix`), ordenada por `item_id` (que crece con la hora de llegada), sin el contenido de ningún sobre. Admite `limit` (50 por defecto, 100 como máximo) y `after` (el `item_id` del último sobre de la página anterior); si quedan más sobres, la respuesta trae `next_after` con el valor que hay que enviar. El cursor sigue sirviendo aunque el sobre que nombra ya se haya borrado. Cada sobre se descarga con `GET /v1/mailbox/{box_id}/items/{item_id}`, con la misma cabecera y el mismo `403`, como `application/octet-stream` (`404 mailbox_item_not_found` si no existe o ha caducado).
* **Tope por buzón.** Un buzón admite a la vez 200 sobres y 100 MiB pendientes de recoger. Al superarlo, `POST /v1/mailbox/{box_id}/items` responde `507 mailbox_full` hasta que el organizador confirme la recepción de alguno o caduquen.
* **Caducidad y tope de buzones.** Un buzón sin sobres pendientes se borra (fila del índice, clave pública y directorio) cuando lleva `SHARE_TTL_DAYS` días sin actividad. Cuenta como actividad registrar el buzón, repetir el registro con la misma clave pública y depositar un sobre; listar, descargar o confirmar sobres no cuenta. El organizador que quiera conservar un buzón sin envíos repite el registro antes de que venza el plazo. Un buzón borrado deja su nombre libre: quien lo registre después lo hace con su propia clave, y los enlaces de invitación anteriores dejan de servir porque su huella no coincide con la clave nueva. El servidor admite 10.000 buzones a la vez (`RELAY_MAX_MAILBOXES`); con el tope alcanzado, `POST /v1/mailbox` responde `507 mailbox_limit_reached` a los nombres nuevos y sigue aceptando el registro repetido de los que ya existen. Al abrir un índice creado antes de existir este plazo, los buzones que ya había cuentan como activos desde ese momento.
* **Estado actual.** El servidor guarda los sobres en disco y acepta `DELETE /v1/mailbox/{box_id}/items/{item_id}` con `X-Delete-Secret` para confirmar la recepción. En la app nativa (`apps/tauri-app`), el organizador persiste la semilla privada `X-Wing` de 32 bytes y el `owner_token` en SQLite (`collaborative_mailboxes`), registra los buzones con `owner_token_hash_b64` solo tras recibir respuesta 2xx (protegiendo cualquier buzón ya existente sin sobrescribir claves y distinguiendo `409` de fallos de red), descarga la lista paginada (`GET /v1/mailbox/{box_id}/items`) y cada sobre (`GET .../items/{item_id}`) enviando el `owner_token` (un `403` se informa como `mailbox_forbidden`), descifra con `open_item` informando los sobres dañados o de otra clave sin bloquear los válidos, pasa las recetas válidas por la vista previa con resolución de conflictos (`ImportBundleModal`) y confirma el borrado en el servidor tras guardar o descartar cada envío. En `apps/web-pwa`, la página `/m/{box_id}#{pk_hash}` comprueba la clave pública contra la invitación, cifra la receta en el navegador y la deposita. La app nativa tiene la orden `cmd_submit_to_mailbox`, pero ninguna pantalla para enviar. En `apps/web-pwa` sigue desactivada la creación de buzones porque el navegador no conserva claves de organizador.

---

## 4. Almacenamiento Local en el Servidor (`crates/relay-server`)

Se elimina por completo `aws-sdk-s3` / Cloudflare R2. El almacenamiento se gestiona en disco local del propio host de `cocinametu.es`:

* **Estructura en disco (`DATA_DIR`, ej. `/var/lib/cocinametu`):**
  ```text
  /var/lib/cocinametu/
  ├── index.sqlite           # Solo metadatos opacos: id, tamaño, expires_at, delete_hash, og_title opcional
  ├── shares/
  │   └── ab/ab83f9...bin    # Sharding por 2 primeros caracteres para rendimiento en ext4/xfs
  ├── mailboxes/
  │   └── {box_id}/
  │       ├── pubkey.bin     # Clave pública X-Wing (1.216 bytes)
  │       └── items/*.bin    # Recetas cifradas pendientes de recoger
  ├── print/
  │   └── {order_id}/        # interior.pdf y cover.pdf de un pedido de imprenta, 72 horas
  ├── spaces.sqlite          # Buzones compartidos: apuntes y cabeceras firmados, peticiones de entrada
  └── spaces/
      └── ab/ab83f9...bin    # Recetas cifradas de los buzones compartidos
  ```
* **Protección del servidor propio (Anti-abuso):**
  * Límite estricto de cuerpo HTTP (`DefaultBodyLimit::max(5 * 1024 * 1024)` en `Axum`).
  * Cuota máxima total de disco configurable por variable de entorno (`MAX_STORAGE_GB=20`); si se alcanza, el servidor rechaza las subidas nuevas con `507` y no borra nada que no haya caducado. Antes de rechazar, borra lo que `index.sqlite` da por caducado y vuelve a comprobar; esa comprobación consulta solo el índice. El recorrido de los directorios del almacén (temporales de escrituras interrumpidas y ficheros sin fila en el índice) se hace únicamente al arrancar y en la tarea periódica, no en cada subida rechazada.
  * Límite de peticiones por IP con un limitador propio (`IpRateLimiter`, sin `tower-governor`): 120 peticiones por minuto en general y 30 subidas por minuto. La IP es la de la conexión cuando `RELAY_TRUSTED_PROXY_HOPS=0`, y en ese caso `X-Forwarded-For` se ignora porque la escribe quien hace la petición. Con `RELAY_TRUSTED_PROXY_HOPS=n` es el n-ésimo valor de `X-Forwarded-For` contando desde la derecha: cada proxy propio añade al final la dirección desde la que recibió la petición, así que solo esos `n` valores son fiables. Si la cabecera tiene menos de `n` valores o el valor no es una dirección IP, cuenta la dirección de la conexión. Las direcciones IPv6 se cuentan por su prefijo /64, porque un mismo abonado dispone de todas las direcciones de ese prefijo; una IPv4 escrita como IPv6 (`::ffff:a.b.c.d`) cuenta como esa IPv4. Cada limitador recuerda como mucho 100.000 direcciones a la vez: con el mapa lleno, una dirección nueva recibe `429` hasta que venzan ventanas, y las que ya tenían ventana siguen atendidas. Las ventanas vencidas se descartan como mucho una vez por segundo, y solo cuando llega una dirección nueva con 10.000 o más registradas.
  * El servidor HTTP (`serve_relay`, `crates/relay-server/src/server.rs`) sirve cada conexión con `hyper` en HTTP/1.1 y no deja ninguna abierta sin plazo: cierra la que no completa las cabeceras en 10 segundos, responde `408` a un cuerpo que deja de llegar durante 30 segundos o a una petición que tarda más de 120 segundos, y atiende como mucho 1.024 conexiones a la vez. Una conexión reutilizable que queda sin uso se cierra al vencer el plazo de cabeceras: con un proxy inverso delante, ese plazo es el tiempo que el proxy puede mantener abiertas sus conexiones hacia el servidor sin usarlas.
  * Los canales de sincronización con navegadores vinculados (`/v1/qr/session/{id}/approve` y `/v1/sync/{channel_id}`) viven solo en memoria y tienen límites propios: 256 MiB entre todos (`RELAY_SYNC_MAX_MEMORY_MB`; lo que no cabe recibe `507 sync_storage_full`), 16 MiB y 64 bloques por canal (se descartan los más antiguos), 10.000 canales (`507 sync_channel_limit_reached`), eliminación tras 30 días sin lecturas ni escrituras y 24 horas después de una revocación. Las dos rutas de escritura cuentan para el límite de 30 subidas por minuto. Una aprobación (`POST /v1/qr/session/{id}/approve`) solo crea el canal si la sesión QR existe, no ha caducado y no está ya aprobada; si el `channel_id` ya existe, activo o revocado, responde `409 channel_already_exists` y no modifica el canal. Lo mismo vale para la aprobación con un código escrito (`POST /v1/qr/code/{code_id}/approve`), que además exige el token de aprobación. Las sesiones de código escrito duran 600 segundos, con un máximo de 20 abiertas por dirección (`429`) y 10.000 en total (`507`). Leer o escribir en un canal (`GET` y `POST /v1/sync/{channel_id}`) exige la cabecera `X-Sync-Token` con el token que los dos extremos derivan de la clave del canal; el servidor guarda su hash, recibido en la aprobación como `sync_token_hash_b64` (obligatorio, 32 bytes), y responde `403` si falta o no coincide (`SPEC.md` §10). Las versiones de la web y de la app anteriores a este cambio no envían el token ni el hash: un navegador vinculado con ellas tiene que vincularse de nuevo.
  * Los buzones compartidos (`/v1/spaces`, `BUZONES_SPEC.md` §5) tienen topes propios, cada uno con su código de error `507` (tabla de variables). El registro de un buzón ocupa como mucho 64 MiB, cada apunte 512 KiB y el contenido de cada receta 5 MiB. Las rutas que escriben cuentan para el límite de 30 subidas por minuto. Al cerrar un buzón se borran sus recetas en el momento, y el resto a los 30 días en la tarea periódica, que borra también las peticiones de entrada de hace 30 días y los ficheros sin fila.
  * Tarea periódica (`tokio::time::interval` cada 6 horas) que elimina de disco y de `index.sqlite` todo registro con `expires_at < now`.
  * Todas las respuestas de `/v1/*` llevan `Cache-Control: no-store` (la de los PDF de imprenta, `private, no-store`): ni el navegador ni el proxy inverso las conservan. Así un enlace anulado o caducado deja de descargarse en cuanto el servidor lo sabe, y un navegador vinculado recibe siempre la lista de cambios actual. El coste es que cada apertura de un enlace vuelve a descargar el paquete cifrado.
* **Variables de entorno del servidor:**

  | Variable | Por defecto | Efecto |
  |---|---|---|
  | `RELAY_DATA_DIR` (alias `DATA_DIR`) | sin valor: almacén en memoria | Raíz del almacén en disco |
  | `MAX_STORAGE_GB` | `20` | Cuota total de disco; admite decimales |
  | `SHARE_TTL_DAYS` | `90` | Caducidad por defecto y máxima de enlaces y sobres, de 1 a 365 días. También son los días sin actividad tras los que se borra un buzón sin sobres pendientes |
  | `RELAY_MAX_MAILBOXES` | `10000` | Buzones registrados a la vez. Con el tope alcanzado, `POST /v1/mailbox` responde `507 mailbox_limit_reached` a los nombres nuevos |
  | `RELAY_MAX_SPACES` | `10000` | Buzones compartidos abiertos a la vez; después, `507 space_limit_reached` |
  | `RELAY_SPACES_PER_IP_PER_DAY` | `20` | Llamadas a `POST /v1/spaces` de cada IP cada 24 horas, creen o no el buzón; después, `429 space_create_rate_limited`. La cuenta vuelve a empezar al reiniciar el servidor |
  | `RELAY_SPACE_MAX_MEMBERS` | `50` | Miembros de cada buzón compartido, de 1 a 50; después, `507 space_members_full` |
  | `RELAY_SPACE_MAX_RECIPES` | `500` | Recetas de cada buzón compartido, sin contar las retiradas; después, `507 space_recipes_full` |
  | `RELAY_SPACE_MAX_MB` | `500` | MiB de cada buzón compartido entre recetas y apuntes; después, `507 space_full` |
  | `RELAY_SPACE_MAX_REQUESTS` | `20` | Peticiones de entrada sin contestar de cada buzón compartido; después, `507 space_requests_full` |
  | `RELAY_SPACE_MAX_EVENTS` | `4900` | Apuntes del registro de cada buzón compartido, de 1 a 4900; después, `507 space_events_full`. Las bajas, el cambio de clave y el cierre se admiten hasta 5.000 |
  | `RELAY_SPACES_MAX_STORAGE_GB` | `10` | Disco para todos los buzones compartidos; admite decimales. Después, `507 space_storage_full`. Lo que ocupan cuenta también para `MAX_STORAGE_GB` |
  | `RELAY_BIND_ADDR` | `127.0.0.1:8787` | Dirección de escucha |
  | `RELAY_STATIC_DIR` | — | Carpeta con la web compilada (`apps/web-pwa/dist`) |
  | `RELAY_PUBLIC_BASE_URL` | `https://cocinametu.es` | Origen público de las URL temporales de PDF |
  | `PRINT_CHECKOUT_BASE_URL` | — | Si está definida, activa el checkout alojado de imprenta (§7) |
  | `PRINT_CHECKOUT_MERCHANT_ID` | — | Identificador de comercio que se añade a la URL de checkout |
  | `PRINT_MAX_PDF_MB` | `64` | Tamaño máximo de cada PDF de imprenta |
  | `RELAY_SYNC_MAX_MEMORY_MB` | `256` | Memoria máxima para los blobs de los canales de sincronización |
  | `RELAY_TRUSTED_PROXY_HOPS` | `0` | Proxies inversos propios delante del servidor, de 0 a 8; decide de dónde sale la IP de los límites de peticiones |
  | `RELAY_HSTS_INCLUDE_SUBDOMAINS` | sin valor | Con `1` o `true`, añade `includeSubDomains` a `Strict-Transport-Security`: los navegadores exigirán HTTPS durante un año en todos los subdominios del dominio |
  | `RELAY_HSTS_PRELOAD` | sin valor | Con `1` o `true`, añade `preload` (declara que el dominio acepta entrar en la lista de precarga de los navegadores). Necesita `RELAY_HSTS_INCLUDE_SUBDOMAINS`; sin ella el servidor no arranca |
  | `RELAY_HEADER_READ_TIMEOUT_SECS` | `10` | Plazo para recibir las cabeceras completas de una petición. Cuenta también el tiempo que una conexión pasa abierta sin enviar nada, incluida una conexión reutilizable entre dos peticiones |
  | `RELAY_BODY_IDLE_TIMEOUT_SECS` | `30` | Tiempo máximo sin recibir datos del cuerpo de una petición; después, `408 request_body_timeout` y cierre de la conexión |
  | `RELAY_REQUEST_TIMEOUT_SECS` | `120` | Tiempo máximo hasta que el servidor empieza a responder; después, `408 request_timeout`. No corta una respuesta ya iniciada (el flujo de eventos de una sesión QR) ni la subida de un PDF de imprenta, que tiene su plazo de 10 minutos |
  | `RELAY_MAX_CONNECTIONS` | `1024` | Conexiones que el servidor atiende a la vez. Las que llegan con el tope alcanzado esperan sin ser aceptadas hasta que se cierra otra |

  Un valor presente pero no válido detiene el arranque con un mensaje de error.
* **Sin migración del formato anterior.** Un `DATA_DIR` creado antes de la Fase 7 (`shares/{id}.json`) no se lee.

---

## 5. Lógica de Importación y Duplicados en Cliente (`crates/db`)

Al abrir un enlace `/s/{id}#key`, escanear un QR `COCINA1:` o abrir un archivo `.cocina`:
1. Muestra vista previa limpia del plato o lista de selección si es un pack de varias recetas (con botón *"Guardar todas"* o selección individual).
2. Si existe `shared_by`, añade automáticamente la atribución familiar (ej. insignia *"De: Abuela Lola"*).
3. **Resolución de conflictos (si `recipe.id` o un `slug + título` idéntico ya existe en el SQLite local):**
   * Si el contenido es idéntico: ignora silenciosamente (*"Ya tienes esta receta al día"*). La comparación ignora los identificadores de receta y de ingredientes, porque el QR no los transporta y una variante guardada los cambia.
   * Si tiene cambios (ej. alguien ajustó cantidades o añadió una nota nueva): muestra 3 opciones claras en un toque:
     1. **Guardar como variante familiar** (conserva tu receta intacta y añade la nueva vinculada).
     2. **Actualizar mi receta** (sustituye guardando copia previa en historial).
     3. **Cancelar**.
4. **Reglas implementadas (`crates/domain/src/import.rs`, usadas por SQLite nativo y por el navegador):**
   * Son candidatas las recetas locales con el mismo `id`, las de mismo `slug` y título, y las variantes familiares de cualquiera de ellas.
   * Si alguna candidata tiene el mismo contenido, la receta ya está; si hay candidatas pero ninguna coincide, hay conflicto con cambios respecto a la candidata principal (primero la de mismo `id`; después una receta que no sea variante).
   * "Guardar como variante familiar" guarda la receta recibida con identificadores nuevos y `variant_of_recipe_id` apuntando a la local. "Actualizar mi receta" conserva el `id`, la valoración, las veces cocinada y la fecha de alta de la local, y archiva la versión anterior en la tabla `recipe_history`.
   * El conflicto se vuelve a calcular al guardar: si el recetario cambió desde la vista previa, no se sobrescribe nada sin una decisión explícita.
5. **Conflictos llegados de un ordenador conectado (`/v1/sync`):**
   * La app los guarda en SQLite (tabla `sync_conflicts`, esquema v6) en la misma transacción que avanza la última secuencia descargada, porque el servidor no los vuelve a entregar.
   * Los ofrece en cada sincronización y al abrir la app, también sin conexión, hasta que la persona decide. Cerrar la ventana no es una decisión. «Dejar la mía» sí lo es.
   * Una versión nueva de la misma receta desde el mismo ordenador sustituye a la anterior.
   * Se borran al decidir, cuando la receta del móvil ya es idéntica o cuando se desconecta el ordenador desde el móvil. Si se desconecta desde el propio ordenador o caduca su conexión, se conservan.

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
3. **Tal como se han construido (Fase 7):**
   * Los textos evitan nombres de algoritmos y términos técnicos. Cada pantalla tiene una acción principal.
   * `ShareSheetBento`: primero pide el nombre de quien comparte (opcional, se recuerda) y ofrece añadir más recetas al mismo envío; después la rejilla 2x2. Al elegir un canal se muestra solo ese canal, con un enlace para volver. El interruptor de la vista previa del chat está dentro del canal «Enlace». Con varias recetas, el canal QR se desactiva.
   * `ImportBundleModal`: admite un enlace pegado, un archivo `.cocina` (pide la contraseña si la tiene) y, donde el motor web lo permite, la lectura de un código con la cámara. Muestra foto, tiempo, raciones y calorías por ración de cada receta en lugar de los anillos nutricionales, para no cargar la lista. Las recetas nuevas vienen marcadas para guardar; ante un conflicto con cambios viene preseleccionada "Guardar como variante familiar", que no modifica nada de lo que ya hay.
   * Entradas: botón «Compartir» en la ficha de la receta; «Importar recetas» en la cabecera de inicio y en Ajustes.
4. **Diferencias de la versión web (`apps/web-pwa`):**
   * La página `/s/{id}#{clave}` muestra el envío completo (todas sus recetas) y abre `ImportBundleModal` con el enlace de la propia página para guardarlas.
   * Con «Guardar mis recetas aquí», la web guarda junto a las recetas los enlaces subidos al servidor (identificador, enlace completo, título, recetas, caducidad y secreto de borrado), así que se pueden anular después de recargar; los caducados se quitan al restaurar. Lo guardado no está protegido frente a quien pueda leer el perfil del navegador (`SPEC.md` §10). Con «Borrarlas de aquí» la lista vive solo en la memoria de la pestaña, y la hoja de envío avisa antes de crear el enlace. «Borrar ahora mis recetas de aquí» y el cambio a «Borrarlas de aquí» borran también la copia guardada de los secretos. En la app de escritorio se guardan en SQLite.
   * "Actualizar mi receta" no guarda historial de la versión anterior en la web; conserva la valoración, las veces cocinada y la foto local si la recibida no trae.
   * Si la web se sirve sin el servidor de enlaces (`POST /v1/share` responde `404` o `405`), el enlace solo se puede abrir en ese mismo navegador y la interfaz lo indica. Si falla la red no se crea ningún enlace.
   * Un enlace de otro servidor se descarga de su origen y depende de que ese servidor permita la petición desde el navegador (CORS).
   * El texto pegado debe ser el enlace solo; un enlace dentro de una frase no se reconoce (vale para las dos apps).

---

## 7. Checkout de Imprenta Alojado (`PrintProvider`)

* `HostedCheckoutPrintProvider` (`crates/relay-server/src/print.rs`) se activa con `PRINT_CHECKOUT_BASE_URL`. `POST /v1/print/checkout` registra el pedido con los SHA-256 declarados de los dos PDF y devuelve la URL de checkout del proveedor, que recibe las URL temporales de los PDF y los datos físicos del libro (páginas, encuadernación, formato, copias y país). El servidor no guarda direcciones ni datos de pago.
* Sin `PRINT_CHECKOUT_BASE_URL` no hay imprenta configurada. `POST /v1/print/quote` sigue devolviendo el presupuesto del estimador local (`LocalEstimatorPrintProvider`), pero `POST /v1/print/checkout` responde `503 print_checkout_unavailable`, no registra ningún pedido y, por tanto, el servidor no acepta ni sirve ningún PDF. Los PDF de imprenta son lo único que el servidor guarda sin cifrar, y solo se guardan cuando hay una imprenta que los va a descargar.
* `POST /v1/print/checkout` cuenta en el límite de subidas por dirección (`429 upload_rate_limit_exceeded`), igual que las demás rutas que escriben en el almacén.
* `PUT /v1/print/files/{order_id}/{interior|cover}.pdf` acepta cada PDF solo si empieza por `%PDF-` y su SHA-256 coincide con el declarado; `GET` de la misma ruta lo sirve durante 72 horas con `Content-Disposition: attachment`, de modo que el navegador lo descarga en lugar de mostrarlo dentro del sitio.
  * Antes de leer el cuerpo, el servidor comprueba, por este orden: el límite de subidas por dirección (`429`), que la petición declara su tamaño con `Content-Length` (`411 content_length_required`; no se admite `Transfer-Encoding: chunked`), que ese tamaño no supera el máximo del PDF (`413 pdf_too_large`) y que el pedido existe (`404 print_order_not_found`). Una petición que falla cualquiera de estas comprobaciones se rechaza sin que el servidor reserve memoria para el PDF.
  * Se leen como mucho 2 PDF a la vez. La tercera subida simultánea recibe `503 print_upload_busy` con `Retry-After: 30`.
  * Cada subida tiene 10 minutos para completarse; pasado ese tiempo el servidor responde `408 upload_timeout` y libera el hueco. Un cuerpo más corto o más largo que el tamaño declarado recibe `400 body_length_mismatch`.
* **Pendiente.** Los nombres de los parámetros de la URL de checkout son genéricos y no están contrastados con la API de ningún proveedor real. La app todavía muestra el presupuesto del estimador local; conectar el botón «Enviar a imprimir» con este flujo requiere elegir proveedor y verificar su contrato. La descarga gratuita de los PDF de imprenta sigue siendo el primer botón del Estudio del Libro.