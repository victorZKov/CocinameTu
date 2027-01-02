# SHARING_SPEC.md — Family Sharing Specification (100% Self-Hosted & Offline)

> English translation of [`SHARING_SPEC.md`](./SHARING_SPEC.md). If they differ, the Spanish version applies.

This document defines the functional, cryptographic, storage and interface model for sharing recipes and recipe books on `cocinametu.es`, removing any dependency on external clouds (no AWS S3 and no Cloudflare R2).

---

## 1. Sharing Principles
1. **100% self-hosted on `cocinametu.es`:** The `crates/relay-server` binary stores the encrypted bundles directly in the server's local file system (`DATA_DIR/shares/` and `DATA_DIR/mailboxes/`), with atomic writes (`temp file` + `rename`) and automatic cleanup of expired files.
2. **E2EE privacy by default:** The server only sees opaque bytes encrypted with `XChaCha20-Poly1305` (direct links) or post-quantum hybrid `X-Wing` (collaborative mailboxes).
3. **Offline resilience:** Every recipe or pack must also be shareable without touching the internet (through a `.cocina` file or a direct screen-to-screen QR code).

---
* **Requests from the app to the server:** the native app only sends requests to an `https://` origin, or `http://` with `127.0.0.1`, `localhost` or `[::1]` (tests on the same machine). All of them use the same client: 25 seconds maximum time, no following of redirects (a `3xx` response is treated as a server failure) and a size limit when reading each response. This includes linking a browser by QR and revoking that link: the revocation secret is not sent to an origin that is not allowed.

## 2. Unified Bundle Format (`ShareBundleV1`)

Both web links and `.cocina` files package the same structure serialised as JSON and compressed with `zstd` (level 3):

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareBundleV1 {
    pub bundle_version: u8,              // 1
    pub bundle_title: Option<String>,    // E.g.: "Tápers rápidos para la uni" (Quick lunch boxes for uni) or None if it is 1 recipe
    pub shared_by: Option<String>,       // E.g.: "Abuela Lola" (Grandma Lola) or "Mamá" (Mum) (optional, chosen when sharing)
    pub exported_at: i64,                // Unix timestamp UTC
    pub recipes: Vec<SharedRecipeEntry>, // Supports from 1 single recipe up to a pack of N recipes
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedRecipeEntry {
    pub doc: RecipeDocV1,
    pub cover_webp: Option<Vec<u8>>,     // Photo optimised on the client (max. 1000px longest side, WebP q=75, <= 220 KB)
}
```

**Covers.** The interface scales down the photo with `canvas` before sending it (`apps/ui-shared/src/sharePhoto.ts`): longest side of 1000 px and quality 0.75; if it is still over 220 KB, it lowers quality and size. The output is WebP where the web engine can encode it and JPEG on WebKit (macOS and iOS), which does not encode WebP from `canvas`. Rust decides the format from the byte signature, not from the declared type, and only accepts WebP or JPEG of up to 220 KB (`cover_bytes_from_data_url`). A received bundle with any other content in `cover_webp` is shown without a photo.

---

## 3. The 4 Sharing Channels

### Channel A: Encrypted Web Link (`https://cocinametu.es/s/{id}#{key}`)
* **Client flow:**
  1. Packages `ShareBundleV1` -> compresses with `zstd` -> generates a random key `K` (256 bits) -> encrypts with `XChaCha20-Poly1305`.
  2. Also generates a random `delete_secret` (32 bytes); stores `delete_secret` in the sender's local SQLite and sends only `BLAKE3(delete_secret)` to the server.
  3. Uploads the blob to `POST https://cocinametu.es/v1/share`.
* **Optional preview in WhatsApp / Telegram (OpenGraph controlled by the user):**
  * **By default (maximum privacy):** The server receives no plaintext metadata and renders generic OpenGraph tags: *"Te han compartido una receta familiar privada en CocinameTu.es"* (Someone has shared a private family recipe with you on CocinameTu.es).
  * **Optional (switch in the UI: *"Mostrar título del plato en la vista previa del mensaje"* (Show the dish title in the message preview)):** The client sends only `public_hint_title` (max. 70 characters, e.g. *"Croquetas de la Abuela — 4 raciones"* (Grandma's croquettes — 4 servings)) and the server injects it into `<meta property="og:title">` when serving `GET /s/{id}`, while ingredients, steps, tips and photos stay end-to-end encrypted.
* **Expiry and revocation:**
  * Default `TTL`: **90 days** (configurable by the server, max. 5 MB per bundle).
  * The sender can press **"Anular enlace"** (Revoke link) on their phone at any time: the app sends `DELETE /v1/share/{id}` with the `X-Delete-Secret` header -> the server verifies `BLAKE3(secret)` and deletes the file from disk immediately.
* **HTTP contract (`crates/relay-server`):**

  | Request | Response |
  |---|---|
  | `POST /v1/share?delete_hash=&ttl_seconds=` with a `multipart/form-data` body (encrypted `blob` and optional text field `public_hint_title`). It also accepts the previous `application/octet-stream` format with `?public_hint_title=` in the query; if both titles arrive, the one in the body takes precedence | `201 { id, size_bytes, expires_at_unix, revocable, public_hint_title }`. Errors: `400`, `413` (more than 5 MB), `429` (more than 30 uploads per minute from one IP) and `507` (disk quota exhausted) |
  | `GET /v1/share/{id}` | `200` with the bundle and `Cache-Control: no-store`; `404` if it does not exist, has expired or has been revoked |
  | `DELETE /v1/share/{id}` with `X-Delete-Secret` | `204`; `403` if the secret does not match or the link was created without `delete_hash`; `404` |
  | `GET /s/{id}` | HTML of the web app with the OpenGraph tags. It never responds `404`, so as not to reveal whether an identifier exists |

  * `id` is 128 random bits in hexadecimal (32 characters). `delete_hash` and `X-Delete-Secret` are sent in `base64url`. All parameters are optional; `ttl_seconds` is clamped to the range between 60 seconds and `SHARE_TTL_DAYS`.
  * The client stores each link it creates in the `share_links` table of its SQLite (identifier, full link, included recipes, delete secret and expiry) so that it can list and revoke it later.

### Channel B: Offline `.cocina` File (AirDrop, WhatsApp attachment, Email, USB)
* Exports the `ShareBundleV1` compressed with `zstd` (in plaintext for maximum future compatibility, or protected with an optional password through `Argon2id` + `XChaCha20-Poly1305`) with the extension **`.cocina`** and MIME type `application/vnd.cocinametu.bundle`.
* A password-protected `.cocina` carries the Argon2id parameters in its header. When opening it, only between 8 MiB and 128 MiB of memory, 1 to 6 iterations and 1 to 4 threads are accepted; the app writes 64 MiB, 3 iterations and 1 thread. A file with other values is rejected without deriving the key (`unsupported_backup_params`).
* It works 100% offline and remains valid 20 years from now even if the web server no longer exists.

### Channel C: Direct Offline QR Code (Screen to Screen in the Kitchen)
* To share a recipe instantly at a family meal with no mobile coverage or Wi-Fi:
  * It takes `RecipeDocV1` (text only, no photo), writes it in a compact positional format, compresses it with `zstd` and encodes it in `base64url` with the prefix `COCINA1:`.
  * If the result is `<= 1,200 bytes`, it shows the QR on screen so that the other device reads it with the camera from «Importar recetas» (Import recipes) and saves the recipe offline. If it does not fit, the interface offers the link or the file.
* **Positional format (version 1).** JSON of arrays without field names: `[version, title, note, servings, prep_minutes, cook_minutes, difficulty, category, [6 flavours], [ingredients], [steps], sender]`. Each ingredient is `[text, canonical_food, quantity, unit, grams, scaling_mode, optional]` and each step `[instruction, timer_seconds, temperature]`. Enumerated values travel as numbers.
* **No identifiers.** The QR carries no recipe or ingredient `id`, because a UUID barely compresses. The receiver generates new identifiers and recognises the recipe by `slug` + title and by content (§5), so reading the same code twice does not duplicate the recipe.
* **Measured capacity** with the test recipes of `crates/crypto` (full QR text, with sender):

  | Ingredients / steps | Native app (`zstd` level 19) | Browser (`ruzstd`) |
  |---|---|---|
  | 4 / 3 | 652 bytes | 968 bytes |
  | 6 / 4 | 814 bytes | 1,192 bytes |
  | 8 / 5 | 922 bytes | 1,400 bytes, does not fit |
  | 10 / 6 | 1,063 bytes | 1,590 bytes, does not fit |
  | 12 / 8 | 1,284 bytes, does not fit | 1,488 bytes, does not fit |

  With the initial format (JSON with field names and identifiers) the recipe with 6 ingredients and 4 steps did not fit even in the native app.
* **Limitations.**
  * In the browser the bundle is compressed with the pure Rust `zstd` encoder (`ruzstd`), which compresses less: from the web at most a recipe of about 6 ingredients and 4 steps fits. The native app reads codes created in the browser and vice versa.
  * Reading with the camera uses the web engine's `BarcodeDetector` API. Where it does not exist (WebKit on iOS and macOS) the «Escanear un código» (Scan a code) button is not shown; the native reader is pending together with the mobile apps.

### Channel D: Collaborative Family Mailbox (`https://cocinametu.es/m/{box_id}#{pk_hash}`)
* Uses post-quantum hybrid encapsulation **`X-Wing` (`X25519 + ML-KEM-768`)**, verifying `BLAKE3(pubkey) == pk_hash`.
* Received shares are stored as individual files in `DATA_DIR/mailboxes/{box_id}/items/{item_id}.bin` until the organiser's phone downloads them, decrypts them locally and confirms receipt to clear the mailbox on the server.
* **Organiser token.** Whoever creates the mailbox generates a random 32-byte secret and sends `owner_token_hash_b64 = base64url(BLAKE3(owner_token))` in the registration. Without that field `POST /v1/mailbox` responds `400 missing_owner_token_hash`. Repeating the registration does not change the stored hash. Listing, downloading and deleting envelopes require the secret in `X-Delete-Secret`; the server compares its hash in constant time. Depositing an envelope and downloading the public key require no credentials.
* **Mailboxes without a hash.** Those registered by earlier versions without `owner_token_hash_b64` still accept deposits and hand out the public key, but respond `403` to listing, downloading and deleting envelopes. Envelopes are deleted when they expire, and the mailbox is deleted when it is left with no envelopes and no activity for the period given below.
* **Collecting envelopes.** `GET /v1/mailbox/{box_id}/items` (with `X-Delete-Secret`; `403 invalid_delete_secret` if it is missing or does not match) returns a page of metadata (`item_id`, `size_bytes`, `created_at_unix`, `expires_at_unix`), ordered by `item_id` (which increases with arrival time), without the content of any envelope. It accepts `limit` (50 by default, 100 at most) and `after` (the `item_id` of the last envelope on the previous page); if more envelopes remain, the response includes `next_after` with the value to send. The cursor keeps working even if the envelope it names has already been deleted. Each envelope is downloaded with `GET /v1/mailbox/{box_id}/items/{item_id}`, with the same header and the same `403`, as `application/octet-stream` (`404 mailbox_item_not_found` if it does not exist or has expired).
* **Limit per mailbox.** A mailbox holds at most 200 envelopes and 100 MiB waiting to be collected. Beyond that, `POST /v1/mailbox/{box_id}/items` responds `507 mailbox_full` until the organiser confirms receipt of some of them or they expire.
* **Expiry and limit of mailboxes.** A mailbox with no pending envelopes is deleted (index row, public key and directory) when it has had no activity for `SHARE_TTL_DAYS` days. Registering the mailbox, repeating the registration with the same public key and depositing an envelope count as activity; listing, downloading or confirming envelopes does not. An organiser who wants to keep a mailbox that receives no shares repeats the registration before the period runs out. A deleted mailbox leaves its name free: whoever registers it afterwards does so with their own key, and the earlier invitation links stop working because their hash does not match the new key. The server accepts 10,000 mailboxes at a time (`RELAY_MAX_MAILBOXES`); once the limit is reached, `POST /v1/mailbox` responds `507 mailbox_limit_reached` to new names and still accepts repeated registration of existing ones. When an index created before this period existed is opened, the mailboxes it already had count as active from that moment.
* **Current state.** The server stores the envelopes on disk and accepts `DELETE /v1/mailbox/{box_id}/items/{item_id}` with `X-Delete-Secret` to confirm receipt. In the native app (`apps/tauri-app`), the organiser persists the 32-byte private `X-Wing` seed and the `owner_token` in SQLite (`collaborative_mailboxes`), registers mailboxes with `owner_token_hash_b64` only after receiving a 2xx response (protecting any existing mailbox without overwriting keys and distinguishing `409` from network failures), downloads the paginated list (`GET /v1/mailbox/{box_id}/items`) and each envelope (`GET .../items/{item_id}`) sending the `owner_token` (a `403` is reported as `mailbox_forbidden`), decrypts with `open_item` reporting envelopes that are damaged or use another key without blocking the valid ones, passes the valid recipes through the preview with conflict resolution (`ImportBundleModal`) and confirms the deletion on the server after saving or discarding each share. In `apps/web-pwa`, the page `/m/{box_id}#{pk_hash}` checks the public key against the invitation, encrypts the recipe in the browser and deposits it. The native app has the command `cmd_submit_to_mailbox`, but no screen for sending. In `apps/web-pwa` mailbox creation is still disabled because the browser does not keep organiser keys.

---

## 4. Local Storage on the Server (`crates/relay-server`)

`aws-sdk-s3` / Cloudflare R2 is removed completely. Storage is managed on the local disk of the `cocinametu.es` host itself:

* **On-disk layout (`DATA_DIR`, e.g. `/var/lib/cocinametu`):**
  ```text
  /var/lib/cocinametu/
  ├── index.sqlite           # Opaque metadata only: id, size, expires_at, delete_hash, optional og_title
  ├── shares/
  │   └── ab/ab83f9...bin    # Sharding by first 2 characters for performance on ext4/xfs
  ├── mailboxes/
  │   └── {box_id}/
  │       ├── pubkey.bin     # X-Wing public key (1,216 bytes)
  │       └── items/*.bin    # Encrypted recipes waiting to be collected
  ├── print/
  │   └── {order_id}/        # interior.pdf and cover.pdf of a print order, 72 hours
  ├── spaces.sqlite          # Shared mailboxes: signed log entries and headers, join requests
  └── spaces/
      └── ab/ab83f9...bin    # Encrypted recipes of the shared mailboxes
  ```
* **Protection of our own server (anti-abuse):**
  * Strict HTTP body limit (`DefaultBodyLimit::max(5 * 1024 * 1024)` in `Axum`).
  * Maximum total disk quota configurable through an environment variable (`MAX_STORAGE_GB=20`); if it is reached, the server rejects new uploads with `507` and deletes nothing that has not expired. Before rejecting, it deletes what `index.sqlite` reports as expired and checks again; that check queries only the index. The walk through the store directories (temporary files from interrupted writes and files with no row in the index) is done only at start-up and in the periodic task, not on each rejected upload.
  * Per-IP request limit with our own limiter (`IpRateLimiter`, without `tower-governor`): 120 requests per minute in general and 30 uploads per minute. The IP is that of the connection when `RELAY_TRUSTED_PROXY_HOPS=0`, and in that case `X-Forwarded-For` is ignored because it is written by whoever makes the request. With `RELAY_TRUSTED_PROXY_HOPS=n` it is the n-th value of `X-Forwarded-For` counting from the right: each of our own proxies appends the address from which it received the request, so only those `n` values are reliable. If the header has fewer than `n` values or the value is not an IP address, the connection address counts. IPv6 addresses are counted by their /64 prefix, because a single subscriber has all the addresses in that prefix; an IPv4 written as IPv6 (`::ffff:a.b.c.d`) counts as that IPv4. Each limiter remembers at most 100,000 addresses at a time: with the map full, a new address receives `429` until windows expire, and those that already had a window are still served. Expired windows are discarded at most once per second, and only when a new address arrives with 10,000 or more recorded.
  * The HTTP server (`serve_relay`, `crates/relay-server/src/server.rs`) serves each connection with `hyper` over HTTP/1.1 and leaves none open without a deadline: it closes a connection that does not complete its headers within 10 seconds, responds `408` to a body that stops arriving for 30 seconds or to a request that takes more than 120 seconds, and serves at most 1,024 connections at a time. A reusable connection that is left unused is closed when the header deadline expires: with a reverse proxy in front, that deadline is the time the proxy may keep its connections to the server open without using them.
  * The synchronisation channels with linked browsers (`/v1/qr/session/{id}/approve` and `/v1/sync/{channel_id}`) live only in memory and have their own limits: 256 MiB across all of them (`RELAY_SYNC_MAX_MEMORY_MB`; what does not fit receives `507 sync_storage_full`), 16 MiB and 64 blocks per channel (the oldest are discarded), 10,000 channels (`507 sync_channel_limit_reached`), removal after 30 days without reads or writes and 24 hours after a revocation. The two write routes count towards the limit of 30 uploads per minute. An approval (`POST /v1/qr/session/{id}/approve`) only creates the channel if the QR session exists, has not expired and is not already approved; if the `channel_id` already exists, active or revoked, it responds `409 channel_already_exists` and does not modify the channel. The same applies to approval with a typed code (`POST /v1/qr/code/{code_id}/approve`), which also requires the approval token. Typed-code sessions last 600 seconds, with a maximum of 20 open per address (`429`) and 10,000 in total (`507`). Reading or writing on a channel (`GET` and `POST /v1/sync/{channel_id}`) requires the `X-Sync-Token` header with the token that both ends derive from the channel key; the server stores its hash, received at approval as `sync_token_hash_b64` (mandatory, 32 bytes), and responds `403` if it is missing or does not match (`SPEC.md` §10). Versions of the web app and of the app earlier than this change send neither the token nor the hash: a browser linked with them has to be linked again.
  * Shared mailboxes (`/v1/spaces`, `BUZONES_SPEC.md` §5) have their own limits, each with its own `507` error code (variables table). The log of a mailbox takes at most 64 MiB, each entry 512 KiB and the content of each recipe 5 MiB. The routes that write count towards the limit of 30 uploads per minute. Closing a mailbox deletes its recipes at once, and the rest after 30 days in the periodic task, which also deletes join requests from 30 days ago and files without a row.
  * Periodic task (`tokio::time::interval` every 6 hours) that removes from disk and from `index.sqlite` every record with `expires_at < now`.
  * All `/v1/*` responses carry `Cache-Control: no-store` (the print PDF response, `private, no-store`): neither the browser nor the reverse proxy keeps them. This way a revoked or expired link stops downloading as soon as the server knows about it, and a linked browser always receives the current list of changes. The cost is that each opening of a link downloads the encrypted bundle again.
* **Server environment variables:**

  | Variable | Default | Effect |
  |---|---|---|
  | `RELAY_DATA_DIR` (alias `DATA_DIR`) | unset: in-memory store | Root of the on-disk store |
  | `MAX_STORAGE_GB` | `20` | Total disk quota; accepts decimals |
  | `SHARE_TTL_DAYS` | `90` | Default and maximum expiry of links and envelopes, from 1 to 365 days. It is also the number of days without activity after which a mailbox with no pending envelopes is deleted |
  | `RELAY_MAX_MAILBOXES` | `10000` | Mailboxes registered at a time. Once the limit is reached, `POST /v1/mailbox` responds `507 mailbox_limit_reached` to new names |
  | `RELAY_MAX_SPACES` | `10000` | Shared mailboxes open at the same time; beyond that, `507 space_limit_reached` |
  | `RELAY_SPACES_PER_IP_PER_DAY` | `20` | Calls to `POST /v1/spaces` from each IP every 24 hours, whether or not they create the mailbox; beyond that, `429 space_create_rate_limited`. The count starts again when the server restarts |
  | `RELAY_SPACE_MAX_MEMBERS` | `50` | Members of each shared mailbox, from 1 to 50; beyond that, `507 space_members_full` |
  | `RELAY_SPACE_MAX_RECIPES` | `500` | Recipes in each shared mailbox, not counting withdrawn ones; beyond that, `507 space_recipes_full` |
  | `RELAY_SPACE_MAX_MB` | `500` | MiB of each shared mailbox, counting recipes and log entries; beyond that, `507 space_full` |
  | `RELAY_SPACE_MAX_REQUESTS` | `20` | Unanswered join requests of each shared mailbox; beyond that, `507 space_requests_full` |
  | `RELAY_SPACE_MAX_EVENTS` | `4900` | Entries in the log of each shared mailbox, from 1 to 4900; beyond that, `507 space_events_full`. Removals, key changes and closing are accepted up to 5,000 |
  | `RELAY_SPACES_MAX_STORAGE_GB` | `10` | Disk for all shared mailboxes; accepts decimals. Beyond that, `507 space_storage_full`. What they use also counts towards `MAX_STORAGE_GB` |
  | `RELAY_BIND_ADDR` | `127.0.0.1:8787` | Listening address |
  | `RELAY_STATIC_DIR` | — | Folder with the built web app (`apps/web-pwa/dist`) |
  | `RELAY_PUBLIC_BASE_URL` | `https://cocinametu.es` | Public origin of the temporary PDF URLs |
  | `PRINT_CHECKOUT_BASE_URL` | — | If set, enables the hosted print checkout (§7) |
  | `PRINT_CHECKOUT_MERCHANT_ID` | — | Merchant identifier added to the checkout URL |
  | `PRINT_MAX_PDF_MB` | `64` | Maximum size of each print PDF |
  | `RELAY_SYNC_MAX_MEMORY_MB` | `256` | Maximum memory for the blobs of the synchronisation channels |
  | `RELAY_TRUSTED_PROXY_HOPS` | `0` | Own reverse proxies in front of the server, from 0 to 8; decides where the IP for the request limits comes from |
  | `RELAY_HSTS_INCLUDE_SUBDOMAINS` | unset | With `1` or `true`, adds `includeSubDomains` to `Strict-Transport-Security`: browsers will require HTTPS for one year on all subdomains of the domain |
  | `RELAY_HSTS_PRELOAD` | unset | With `1` or `true`, adds `preload` (declares that the domain agrees to be included in the browsers' preload list). Requires `RELAY_HSTS_INCLUDE_SUBDOMAINS`; without it the server does not start |
  | `RELAY_HEADER_READ_TIMEOUT_SECS` | `10` | Deadline for receiving the complete headers of a request. It also counts the time a connection stays open without sending anything, including a reusable connection between two requests |
  | `RELAY_BODY_IDLE_TIMEOUT_SECS` | `30` | Maximum time without receiving data from a request body; after that, `408 request_body_timeout` and the connection is closed |
  | `RELAY_REQUEST_TIMEOUT_SECS` | `120` | Maximum time until the server starts to respond; after that, `408 request_timeout`. It does not cut off a response that has already started (the event stream of a QR session) or the upload of a print PDF, which has its own 10-minute deadline |
  | `RELAY_MAX_CONNECTIONS` | `1024` | Connections the server serves at a time. Those arriving when the limit is reached wait without being accepted until another one closes |

  A value that is present but invalid stops start-up with an error message.
* **No migration from the previous format.** A `DATA_DIR` created before Phase 7 (`shares/{id}.json`) is not read.

---

## 5. Client Import and Duplicate Logic (`crates/db`)

When opening a `/s/{id}#key` link, scanning a `COCINA1:` QR or opening a `.cocina` file:
1. Shows a clean preview of the dish, or a selection list if it is a pack of several recipes (with a *"Guardar todas"* (Save all) button or individual selection).
2. If `shared_by` exists, it automatically adds the family attribution (e.g. a *"De: Abuela Lola"* (From: Grandma Lola) badge).
3. **Conflict resolution (if an identical `recipe.id` or `slug + title` already exists in the local SQLite):**
   * If the content is identical: ignores it silently (*"Ya tienes esta receta al día"* (You already have this recipe up to date)). The comparison ignores recipe and ingredient identifiers, because the QR does not carry them and a saved variant changes them.
   * If there are changes (e.g. someone adjusted quantities or added a new note): shows 3 clear options, each one tap away:
     1. **Guardar como variante familiar** (Save as a family variant) (keeps your recipe intact and adds the new one linked to it).
     2. **Actualizar mi receta** (Update my recipe) (replaces it, saving a previous copy in the history).
     3. **Cancelar** (Cancel).
4. **Implemented rules (`crates/domain/src/import.rs`, used by native SQLite and by the browser):**
   * The candidates are the local recipes with the same `id`, those with the same `slug` and title, and the family variants of any of them.
   * If any candidate has the same content, the recipe is already there; if there are candidates but none matches, there is a conflict with changes relative to the main candidate (first the one with the same `id`; then a recipe that is not a variant).
   * "Guardar como variante familiar" saves the received recipe with new identifiers and `variant_of_recipe_id` pointing to the local one. "Actualizar mi receta" keeps the local recipe's `id`, rating, times cooked and date added, and archives the previous version in the `recipe_history` table.
   * The conflict is computed again on saving: if the recipe book changed since the preview, nothing is overwritten without an explicit decision.
5. **Conflicts arriving from a connected computer (`/v1/sync`):**
   * The app stores them in SQLite (table `sync_conflicts`, schema v6) in the same transaction that advances the last downloaded sequence, because the server does not deliver them again.
   * It offers them on every synchronisation and when the app is opened, also offline, until the person decides. Closing the window is not a decision. «Dejar la mía» (Keep mine) is one.
   * A new version of the same recipe from the same computer replaces the previous one.
   * They are deleted when a decision is made, when the recipe on the phone is already identical or when the computer is disconnected from the phone. If it is disconnected from the computer itself or its connection expires, they are kept.

---

## 6. UI Components in the "Mercado Fresco Pop" Style (`UI_SPEC.md`)

1. **`ShareSheetBento.svelte` (bottom drawer when pressing Share):**
   * Quick optional field: *"¿Quién la comparte?"* (Who is sharing it?) (e.g. `Víctor` / `Familia García`) + switch *"Mostrar nombre del plato en WhatsApp"* (Show the dish name in WhatsApp).
   * 2x2 Bento grid of channels:
     * Tangerine card (`--color-tangerine-light`): **Enlace Familiar (`cocinametu.es`)** (Family link) -> copies the link or opens the phone's native share menu.
     * Mint card (`--color-mint-light`): **Código QR en Pantalla** (QR code on screen) -> shows an instant offline QR.
     * Saffron card (`--color-saffron-light`): **Archivo `.cocina`** (`.cocina` file) -> saves/sends a permanent offline file.
     * Raspberry card (`--color-berry-light`): **Enviar a un Libro Colaborativo** (Send to a collaborative book) -> paste a family mailbox code.
   * Compact list below, if the recipe already has active links, with an *"Anular enlace"* (Revoke link) button.
2. **`ImportBundleModal.svelte`:**
   * Festive welcome card on receiving recipes: *"¡Te han pasado 3 recetas de Mamá!"* (You have been sent 3 recipes from Mum!), preview of photos/nutrition rings and a friendly conflict selector if any of them was already there.
3. **As built (Phase 7):**
   * The texts avoid algorithm names and technical terms. Each screen has one primary action.
   * `ShareSheetBento`: first asks for the name of the person sharing (optional, remembered) and offers to add more recipes to the same share; then the 2x2 grid. When a channel is chosen only that channel is shown, with a link to go back. The chat preview switch is inside the «Enlace» (Link) channel. With several recipes, the QR channel is disabled.
   * `ImportBundleModal`: accepts a pasted link, a `.cocina` file (asks for the password if it has one) and, where the web engine allows it, reading a code with the camera. It shows the photo, time, servings and calories per serving of each recipe instead of the nutrition rings, so as not to overload the list. New recipes come ticked to be saved; for a conflict with changes, "Guardar como variante familiar" (Save as a family variant) is preselected, which modifies nothing that is already there.
   * Entry points: «Compartir» (Share) button on the recipe page; «Importar recetas» (Import recipes) in the home header and in Settings.
4. **Differences in the web version (`apps/web-pwa`):**
   * The `/s/{id}#{key}` page shows the complete share (all its recipes) and opens `ImportBundleModal` with the page's own link to save them.
   * With «Guardar mis recetas aquí» (Save my recipes here), the web app stores, alongside the recipes, the links uploaded to the server (identifier, full link, title, recipes, expiry and delete secret), so they can be revoked after reloading; expired ones are removed on restore. What is stored is not protected against anyone who can read the browser profile (`SPEC.md` §10). With «Borrarlas de aquí» (Delete them from here) the list lives only in the tab's memory, and the share sheet warns before creating the link. «Borrar ahora mis recetas de aquí» (Delete my recipes from here now) and switching to «Borrarlas de aquí» also delete the stored copy of the secrets. In the desktop app they are stored in SQLite.
   * "Actualizar mi receta" (Update my recipe) does not keep a history of the previous version on the web; it keeps the rating, times cooked and the local photo if the received one has none.
   * If the web app is served without the link server (`POST /v1/share` responds `404` or `405`), the link can only be opened in that same browser and the interface says so. If the network fails, no link is created.
   * A link from another server is downloaded from its origin and depends on that server allowing the request from the browser (CORS).
   * The pasted text must be the link alone; a link inside a sentence is not recognised (applies to both apps).

---

## 7. Hosted Print Checkout (`PrintProvider`)

* `HostedCheckoutPrintProvider` (`crates/relay-server/src/print.rs`) is enabled with `PRINT_CHECKOUT_BASE_URL`. `POST /v1/print/checkout` registers the order with the declared SHA-256 of the two PDFs and returns the provider's checkout URL, which receives the temporary URLs of the PDFs and the physical data of the book (pages, binding, format, copies and country). The server stores no addresses or payment data.
* Without `PRINT_CHECKOUT_BASE_URL` no print service is configured. `POST /v1/print/quote` still returns the quote from the local estimator (`LocalEstimatorPrintProvider`), but `POST /v1/print/checkout` responds `503 print_checkout_unavailable`, registers no order and, therefore, the server neither accepts nor serves any PDF. The print PDFs are the only thing the server stores unencrypted, and they are only stored when there is a print service that is going to download them.
* `POST /v1/print/checkout` counts towards the per-address upload limit (`429 upload_rate_limit_exceeded`), like the other routes that write to the store.
* `PUT /v1/print/files/{order_id}/{interior|cover}.pdf` accepts each PDF only if it begins with `%PDF-` and its SHA-256 matches the declared one; `GET` on the same route serves it for 72 hours with `Content-Disposition: attachment`, so that the browser downloads it instead of displaying it within the site.
  * Before reading the body, the server checks, in this order: the per-address upload limit (`429`), that the request declares its size with `Content-Length` (`411 content_length_required`; `Transfer-Encoding: chunked` is not accepted), that this size does not exceed the PDF maximum (`413 pdf_too_large`) and that the order exists (`404 print_order_not_found`). A request that fails any of these checks is rejected without the server reserving memory for the PDF.
  * At most 2 PDFs are read at a time. The third simultaneous upload receives `503 print_upload_busy` with `Retry-After: 30`.
  * Each upload has 10 minutes to complete; after that time the server responds `408 upload_timeout` and frees the slot. A body shorter or longer than the declared size receives `400 body_length_mismatch`.
* **Pending.** The parameter names of the checkout URL are generic and have not been checked against the API of any real provider. The app still shows the quote from the local estimator; connecting the «Enviar a imprimir» (Send to print) button to this flow requires choosing a provider and verifying its contract. The free download of the print PDFs is still the first button in the Book Studio.
