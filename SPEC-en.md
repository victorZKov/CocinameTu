# SPEC.md — Local-First & Zero-Cloud-AI Family Recipe Book (iOS, Android, Web & Print)

> English translation of [`SPEC.md`](./SPEC.md). If they differ, the Spanish version applies.

## 1. Vision and Non-Negotiable Principles
Cross-platform application (iOS, Android and minimalist Web) to digitise, nutritionally analyse, improve, share and print family recipe books **without depending on external AI APIs or paying for tokens in the cloud**.

### Architectural Rules for the Coding Agent
1. **Zero-Cloud-AI (100% on-device AI):** It is forbidden to integrate clients for OpenAI, Anthropic, Gemini Cloud or any remote LLM. All language, vision and search processing happens locally on the phone or browser.
2. **Strict Local-First:** The source of truth is a local SQLite file on the device. The app works offline for scanning, structuring, semantic search, nutrition calculation, suggestions and generation of print-ready PDFs.
3. **Single core in Rust (`core`):** Business logic, validation, fallback heuristic parser, local vector engine (`DeterministicEmbedder` active in the app; `CandleBertEmbedder` with `candle` available in the crate), SQLite, nutrition calculation, culinary rule engine and editorial layout (`typst`) live in shared Rust crates.
4. **Graceful degradation on old hardware:** If a phone has no NPU or operating system LLM (Apple `FoundationModels` or Android `Gemini Nano / AICore`), the app automatically falls back to the **Deterministic Recipe Parser in Rust** + **Culinary Rule Engine** without blocking any functionality.
5. **Backend reduced to blind infrastructure ("Dumb Relay"):** The micro-server in Rust (`Axum`) processes neither text nor AI. It only stores opaque encrypted blobs on the server's own disk (without Cloudflare R2 or S3) to share family links and, optionally, handles physical orders against a Print-on-Demand API.
6. **Hybrid Post-Quantum end-to-end privacy (PQ/T E2EE):** Recipes shared by link are compressed (`zstd`), authenticated (`BLAKE3`) and encrypted on the client with `XChaCha20-Poly1305` (256 bits, quantum-resistant), sending the key in the `#key` fragment (which by the HTTP standard never travels to the server). The collaborative family mailboxes use hybrid post-quantum encapsulation **`X-Wing`** (`X25519` + `ML-KEM-768` FIPS 203) with anti-MITM verification of the `BLAKE3` hash of the public key in the `#fragment`, and signed packages require dual signatures **`Ed25519` + `ML-DSA-65`** (FIPS 204), 100 % in pure Rust compatible with `wasm32-unknown-unknown`, iOS and Android.

---

## 2. Selected Technology Stack

* **Monorepo Workspace:** Cargo workspace (Rust Edition 2021/2024) + pnpm workspace (Frontend).
* **Cross-Platform Shell (iOS / Android / Desktop):** **Tauri v2**.
* **Frontend UI (Mobile + Web):** **Svelte 5** (Runes) + strict TypeScript + clean CSS with an editorial style.
* **On-Device AI Architecture (3 local pillars):**
  1. **Native System OCR:** `VisionKit` (`VNRecognizeTextRequest` on iOS) and `Google ML Kit Text Recognition v2` (bundled on Android; recognition happens on the device, and the sending of SDK diagnostic data to Google is disabled in the plugin manifest). On Web/Desktop without native OCR: lightweight fallback with `ocrs` (OCR engine written in pure Rust, compilable to Wasm) or text/URL input.
  2. **Operating System Local LLM (`tauri-plugin-local-ai`):**
     * **iOS (iOS 26+ with Apple Intelligence):** `FoundationModels` framework (`SystemLanguageModel` with `@Generable` for typed structured JSON output).
     * **Android (AICore-compatible devices):** `ML Kit GenAI APIs` (`GenerativeModel` on local **Gemini Nano**, managing system battery quotas; currently the Android bridge is a stub that returns `available: false` with reason `not_implemented` until the GenAI dependency is integrated).
     * **Universal Fallback (old phones and Web):** `crates/heuristic-nlp` in Rust (lexical segmenter for ingredients, quantities, units, times and temperatures + expert engine for culinary improvements).
  3. **Local Conceptual and Semantic Vectors (`crates/local-embed`):** In production the application runs **`DeterministicEmbedder`** (lexical hash of terms + twelve culinary concept groups in pure Rust, 0 MB download, normalised `FLOAT[256]` vectors), which guarantees deterministic compatibility between platforms without requiring external weights. The `crates/local-embed` crate also includes `CandleBertEmbedder` (`candle-core` + `candle-transformers` for BERT models with Matryoshka truncation to `256` dimensions), implemented in the library but not connected to app startup.
* **Local Persistence:** `rusqlite` (`bundled`) + **FTS5** (lexical search) + `recipes_vec` table (IEEE-754 LE `BLOB` of 256 `f32` values, a format compatible with a future adoption of `sqlite-vec` without migrating data) queried by full scan with the project's own Rust scalar functions `vec_cosine_similarity` and `vec_distance_cosine`.
* **Editorial / PDF Engine:** **`typst`** + **`typst-pdf`** embedded in Rust to generate `interior.pdf` and `cover.pdf` locally.
* **Sovereign Backups:** Compressed `.tar.zst` snapshots exportable to iCloud Drive / Google Drive (native system picker) and **WebDAV** (Nextcloud/local NAS).
* **Minimal Backend ("Blind Relay"):** Rust + `axum` + `tokio` + `rustls`, with storage on local disk (`DATA_DIR` + `index.sqlite`) and its own rate limiter. No `aws-sdk-s3`, Cloudflare R2 or `tower-governor`.

---

## 3. Monorepo Structure

```text
recetario/
├── Cargo.toml                  # Rust root workspace
├── package.json                # Frontend workspace (pnpm)
├── SPEC.md                     # This document
├── crates/
│   ├── domain/                 # Pure types, serde schemas, validation, non-linear scaling
│   ├── db/                     # SQLite, migrations, FTS5, vector table recipes_vec (BLOB f32[256]), nutrition dataset
│   ├── local-embed/            # Local 256d vectors: DeterministicEmbedder (active in the app) + CandleBertEmbedder (optional in the crate)
│   ├── heuristic-nlp/          # Deterministic ES/EN parser for ingredients/steps + culinary engine
│   ├── nutrition/              # Deterministic engine for nutrition calculation, conversion to grams and allergens
│   ├── importer/               # schema.org/Recipe HTML parser + OCR output cleaner
│   ├── crypto/                 # Hybrid PQC E2EE in pure Rust: XChaCha20-Poly1305, BLAKE3, X-Wing (X25519+ML-KEM-768), Ed25519+ML-DSA-65, Argon2id
│   ├── book-engine/            # Algorithmic/local curator, Typst templates, DPI check and PDF
│   ├── sync-backup/            # .tar.zst snapshots, WebDAV, .cocina files, encrypted family mailbox
│   ├── wasm-web/               # wasm-bindgen bindings for 100% local execution in the browser
│   └── relay-server/           # Minimal blind backend in Axum (links and mailboxes on local disk + Print-on-Demand)
├── apps/
│   ├── ui-shared/              # Svelte 5 components (Cooking Mode, Editor, Search, Book Studio)
│   ├── tauri-app/              # Tauri v2 container (iOS, Android, Desktop)
│   │   ├── src-tauri/          # Rust orchestrator between native plugins and domain crates
│   │   └── plugins/
│   │       ├── tauri-plugin-local-ocr/        # Swift VisionKit / Kotlin ML Kit Text
│   │       ├── tauri-plugin-local-ai/         # Swift FoundationModels / Kotlin ML Kit GenAI (Nano)
│   │       ├── tauri-plugin-local-speech/     # Local dictation: Swift Speech / Kotlin ML Kit GenAI Speech (Phase 8)
│   │       └── tauri-plugin-mobile-security/  # FaceID/BiometricPrompt, WakeLock, share menu (vault not connected)
│   └── web-pwa/                # Minimalist family web (ui-shared + wasm-web)
└── assets/
    ├── nutrition_seed.sqlite   # Compact seed catalogue (163 foods + 30 substitutions, generated by crates/seed-builder)
    ├── models/                 # Quantised embedding model (~25 MB) and tokenizer.json vocabulary
    └── typst_templates/        # Editorial templates (family classic, modern, spiral)
```

---

## 4. Local Data Model (SQLite)

Dates as UTC Unix timestamp (`INTEGER`). Identifiers in **UUIDv7**.

```sql
-- 1. Main recipe table
CREATE TABLE recipes (
    id TEXT PRIMARY KEY,                      -- UUIDv7
    slug TEXT NOT NULL,
    title TEXT NOT NULL,
    author_note TEXT,                         -- Family story or trick ("El toque de la abuela", grandma's touch)
    source_type TEXT NOT NULL,                -- 'ocr_photo', 'url', 'manual', 'shared', 'voice_dictation'
    source_url TEXT,
    extraction_engine TEXT NOT NULL,          -- 'apple_fm', 'gemini_nano', 'schema_org', 'rust_heuristic'
    servings_base INTEGER NOT NULL DEFAULT 4,
    prep_minutes INTEGER NOT NULL DEFAULT 0,
    cook_minutes INTEGER NOT NULL DEFAULT 0,
    total_minutes INTEGER GENERATED ALWAYS AS (prep_minutes + cook_minutes) VIRTUAL,
    difficulty TEXT NOT NULL DEFAULT 'easy',  -- 'easy', 'medium', 'hard'
    dish_category TEXT NOT NULL,              -- 'starter', 'main', 'soup', 'dessert', 'sauce', 'drink'
    flavor_profile_json TEXT NOT NULL,        -- JSON: {"sweet":1,"salty":3,"sour":1,"bitter":0,"umami":4,"spicy":2}
    dietary_flags_json TEXT NOT NULL,         -- JSON array: ["gluten_free", "vegetarian", "lactose_free", ...]
    nutrition_per_serving_json TEXT,          -- Cached JSON calculated deterministically
    times_cooked INTEGER NOT NULL DEFAULT 0,
    family_rating INTEGER,                    -- 1..5
    raw_json TEXT NOT NULL,                   -- Complete serialised RecipeDocV1
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
);

-- 2. Normalised ingredients
CREATE TABLE recipe_ingredients (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL,
    display_text TEXT NOT NULL,               -- E.g.: "2 cucharadas soperas de AOVE" (2 tablespoons of extra virgin olive oil)
    canonical_food_id TEXT,                   -- Logical FK to food_catalog
    quantity_value REAL,                      -- E.g.: 2.0
    quantity_unit TEXT,                       -- E.g.: "tbsp"
    normalized_grams REAL,                    -- E.g.: 27.0 (calculated from a table of densities/household measures)
    scaling_mode TEXT NOT NULL DEFAULT 'linear', -- 'linear', 'sublinear_spice', 'fixed_frying', 'leavening'
    optional INTEGER NOT NULL DEFAULT 0
);

-- 3. Preparation steps
CREATE TABLE recipe_steps (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    step_number INTEGER NOT NULL,
    instruction TEXT NOT NULL,
    timer_seconds INTEGER,
    temperature_celsius INTEGER
);

-- 4. Local media
CREATE TABLE recipe_media (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    local_rel_path TEXT NOT NULL,
    width_px INTEGER NOT NULL,
    height_px INTEGER NOT NULL,
    sha256_hash TEXT NOT NULL,
    is_cover INTEGER NOT NULL DEFAULT 0
);

-- 5. Nutrition catalogue + culinary densities (per 100g of edible portion)
CREATE TABLE food_catalog (
    food_id TEXT PRIMARY KEY,
    name_es TEXT NOT NULL,
    aliases_es TEXT NOT NULL,                 -- Synonyms ("AOVE,aceite de oliva,aceite virgen")
    density_g_per_ml REAL DEFAULT 1.0,        -- E.g.: oil=0.91, flour=0.55, honey=1.42 (converts cups/spoons to grams without AI)
    avg_unit_weight_g REAL,                   -- Average weight per unit if applicable (e.g.: 1 medium egg = 55g, 1 garlic clove = 5g)
    culinary_role TEXT NOT NULL,              -- 'fat', 'sweetener', 'flour', 'protein', 'vegetable', 'spice', 'dairy', 'liquid'
    flavor_contribution_json TEXT NOT NULL,   -- Base contribution to the flavour profile (for deterministic flavour inference)
    kcal_100g REAL NOT NULL,
    protein_g REAL NOT NULL,
    carbs_g REAL NOT NULL,
    sugars_g REAL NOT NULL,
    fat_g REAL NOT NULL,
    saturated_fat_g REAL NOT NULL,
    fiber_g REAL NOT NULL,
    sodium_mg REAL NOT NULL,
    allergens_json TEXT NOT NULL              -- ["gluten", "milk", "egg", "nuts", ...]
);

-- 6. Table of verified culinary substitutions (for improvement suggestions without depending on the cloud)
CREATE TABLE culinary_substitutions (
    id TEXT PRIMARY KEY,
    target_goal TEXT NOT NULL,                -- 'lower_fat', 'gluten_free', 'vegan', 'boost_umami', 'reduce_sugar'
    from_food_id TEXT,                        -- Source ingredient or role
    from_culinary_role TEXT,
    replacement_text_es TEXT NOT NULL,        -- E.g.: "Sustituir mitad de la nata por yogur griego natural o leche evaporada" (Replace half of the cream with plain Greek yoghurt or evaporated milk)
    gram_ratio REAL NOT NULL DEFAULT 1.0,
    technique_note_es TEXT                    -- E.g.: "Añadir fuera del fuego para evitar que se corte" (Add off the heat to prevent curdling)
);

-- 7. FTS5 lexical index
CREATE VIRTUAL TABLE recipes_fts USING fts5(
    recipe_id UNINDEXED,
    title,
    ingredients_text,
    author_note,
    tags_text,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- 8. Local vector table (256 f32 IEEE-754 LE dimensions generated by crates/local-embed, applied in migrations_v2.sql; format compatible with a future adoption of sqlite-vec)
CREATE TABLE IF NOT EXISTS recipes_vec (
    recipe_id TEXT PRIMARY KEY REFERENCES recipes(id) ON DELETE CASCADE,
    embedding BLOB NOT NULL
);

-- 9. Recipe Book Projects
CREATE TABLE book_projects (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    subtitle TEXT,
    dedication TEXT,
    trim_size TEXT NOT NULL DEFAULT '170x240mm',
    binding_type TEXT NOT NULL DEFAULT 'hardcover', -- 'hardcover', 'paperback', 'coil'
    paper_ppi INTEGER NOT NULL DEFAULT 400,
    structure_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
```

---

## 5. Domain Contracts and Local AI Interface in Rust

### 5.1. Canonical Recipe Structure (`crates/domain`)

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipeDocV1 {
    pub schema_version: u8, // 1
    pub id: String,
    pub title: String,
    pub author_note: Option<String>,
    pub servings_base: u8,
    pub prep_minutes: u16,
    pub cook_minutes: u16, // prep_minutes + cook_minutes <= 65,535; `validate()` rejects a larger sum
    pub difficulty: Difficulty,
    pub category: DishCategory,
    pub flavors: FlavorProfile,
    pub ingredients: Vec<IngredientItem>,
    pub steps: Vec<StepItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ScalingMode {
    Linear,          // factor = target / base
    SublinearSpice,  // factor = (target / base).powf(0.70)
    Leavening,       // factor = (target / base).powf(0.85)
    FixedFrying,     // keeps the base amount and shows a culinary warning in the UI
}
```

### 5.2. Contract of the Native Plugin `tauri-plugin-local-ai`

 The models built into phones usually have small context windows (typically ~4,096 tokens per session in `FoundationModels`, and similar limits plus battery quotas in `Gemini Nano`). Therefore, **it is forbidden to send them long prompts or multiple recipes at once**.

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LocalAiCapability {
    AppleFoundationModels, // iOS 26+ with Apple Intelligence active
    AndroidGeminiNano,     // Android with AICore / ML Kit GenAI downloaded
    Unavailable(String),   // Old hardware, disabled by the user, or Web
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LocalAiError {
    NotSupported,
    BatteryQuotaExceeded,  // Specific to Android AICore: activate the heuristic fallback immediately
    ContextWindowExceeded, // > ~3,500 input+output tokens
    SchemaValidationFailed(String),
}

pub trait OnDeviceAssistant {
    fn capability(&self) -> LocalAiCapability;
    /// Maximum 2,500 characters of clean OCR input -> returns a structured draft
    fn structure_ocr_recipe(&self, clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError>;
    /// Writes or polishes suggestions starting from the already calculated deterministic substitutions
    fn polish_improvement_tips(&self, recipe: &RecipeDocV1, rule_hints: &[String]) -> Result<Vec<String>, LocalAiError>;
    /// Sorts a compact batch (max. 60 lines "id|title|category") into chapters for the book
    fn organize_book_chapters(&self, compact_catalog: &str, user_theme: &str) -> Result<BookOutline, LocalAiError>;
}
```

---

## 6. 100 % Local Pipelines in Detail

### 6.1. Scanning, Import and Cascade Classification (Cost 0 €)
1. **Import by URL (`crates/importer`):**
   * Downloads the HTML directly from the device and extracts `application/ld+json` (`schema.org/Recipe`) or microdata. It does not even need to wake the phone's NPU.
2. **Scan of a Photo / Book / Manuscript:**
   * **Step 1 (Native OCR):** `VisionKit` (iOS) or `ML Kit Text Recognition` (Android) extracts text blocks with their spatial coordinates `(x, y, width, height)`, so that ingredient columns are not mixed with method columns.
   * **Step 2 (Attempt with the Operating System LLM):**
     * If `capability()` is `AppleFoundationModels` (using `@Generable` in Swift) or `AndroidGeminiNano` (using a short structured prompt in Kotlin), the model converts the OCR text into `RecipeDocV1` in ~1–3 seconds.
   * **Step 3 (Deterministic Fallback in Rust — `crates/heuristic-nlp`):**
     * If the phone is old or Android reports `BatteryQuotaExceeded`, the Rust parser takes over:
       * It detects ingredient lines with a PEG/regex grammar of quantities (`1/2`, `250 g`, `2 cdas` (2 tablespoons), `una pizca de` (a pinch of)) and matches against `food_catalog`.
       * It extracts times (`25 min`, `media hora` (half an hour) -> `timer_seconds`) and temperatures (`180 ºC`, `horno fuerte` (hot oven)) from the step paragraphs.
       * It infers the `FlavorProfile` and the category by adding up the relative weights of `flavor_contribution_json` from the local catalogue.
   * **Step 4 (Quick Review in the UI):** It always opens the pre-filled card so that the user can confirm or adjust it in 5 seconds before saving.

### 6.2. Nutritional Analysis and Measure Conversion without Hallucinations (`crates/nutrition`)
No LLM (local or remote) performs nutritional arithmetic:
1. **Deterministic normalisation to grams:**
   * If the recipe is already in `g` or `kg`, direct conversion.
   * If it is in household volume (`cucharada` (tablespoon) = 15 ml, `cucharadita` (teaspoon) = 5 ml, `vaso/taza` (glass/cup) = 240 ml), Rust multiplies the volume by the ingredient's `density_g_per_ml` in `food_catalog` (e.g. 1 cup of flour = $240 \times 0.55 = 132\text{ g}$; 1 tablespoon of extra virgin olive oil = $15 \times 0.91 = 13.6\text{ g}$).
   * If it is in units (`2 huevos` (2 eggs), `3 dientes de ajo` (3 cloves of garlic)), it multiplies by `avg_unit_weight_g`.
2. **Exact sum of macronutrients and allergens:**
   $$\text{Macro}_{\text{serving}} = \frac{1}{\text{servings\_base}} \sum_{i=1}^{n} \left( \frac{\text{grams}_i}{100.0} \times \text{Macro}_{100\text{g}, i} \right)$$
3. **Hybrid Improvement Suggestions (Expert Engine + Local Wording):**
   * On pressing *«Hacer más ligera»* (Make it lighter), *«Sin gluten»* (Gluten-free), *«Potenciar umami»* (Boost umami) or *«Reducir azúcar»* (Reduce sugar), Rust cross-checks the recipe's ingredients against the verified `culinary_substitutions` table and identifies where the excess calories or the actual allergen come from (e.g. *«El 62 % de la grasa saturada proviene de los 200 ml de nata»* (62 % of the saturated fat comes from the 200 ml of cream)).
   * If the phone has an active local LLM, Rust passes it those verified facts in a 300-token prompt only to write a natural suggestion adapted to the steps of the dish; if there is no local LLM, it shows the verified technical substitution cards directly. It is saved as a **Variant** without overwriting the original.

### 6.3. Plain-Language Search 100% on the Device (`crates/local-embed` + `crates/db`)
For queries such as *«cena ligera con pescado o verdura en menos de 25 minutos con toque picante»* (light dinner with fish or vegetables in under 25 minutes with a spicy touch):
1. **Explicit filter extractor in Rust (< 1 ms):** Converts hard constraints into SQL clauses (`total_minutes <= 25`, `spicy >= 2`, dietary flags such as `sin gluten` (gluten-free) / `vegetariano` (vegetarian)).
2. **Local deterministic vectorisation (`DeterministicEmbedder`):** When a recipe is saved (and when a search is typed), the application uses `DeterministicEmbedder` from `crates/local-embed` to generate a normalised `FLOAT[256]` vector (term hashing + culinary concept clusters) in under a millisecond without downloading external models (the neural engine `CandleBertEmbedder` remains available in the crate but is not connected to the app).
3. **Hybrid RRF Fusion (`Reciprocal Rank Fusion`):** Combines the results of `recipes_fts` (lexical BM25) and `recipes_vec` (a table of `BLOB`s of 256 `f32` values, evaluated by full scan with the project's own Rust scalar functions `vec_cosine_similarity` and `vec_distance_cosine`) while applying the SQL filters. No network and consistent across iOS, Android and Web; as a known limit, the vector cost grows linearly with the number of recipes (acceptable for family recipe collections of hundreds of entries), and the binary format allows `sqlite-vec` to be adopted later without migrating data.

### 6.4. Biometric Security, Post-Quantum Encrypted Sharing and Backups
* **Biometrics, Passkeys and PQ/T Hybrid Signatures:**
  * The mobile application can ask for face, fingerprint or passcode in order to open. It does not store keys in the iOS Keychain or in the Android Keystore: the `tauri-plugin-mobile-security` plugin has those commands, but the app does not call them and the mailbox key is stored in SQLite. The web does not use WebAuthn and does not protect with a key what it stores in the browser (§10). Pairing/packages signed with a **hybrid digital signature `Ed25519` + `ML-DSA-65` (FIPS 204)**, requiring both halves to be valid. The keys, the deletion and revocation secrets and the passwords held by the Rust types (`BackupProtection`, `WebDavConfig`) are wiped from memory with `zeroize` when dropped, and their `Debug` does not print them. A password that arrives from the interface as text (argument of a Tauri command or of a `wasm-web` function) is not wiped until it passes into one of those types.
* **Direct E2EE Sharing (`#key`) on Static Storage:**
  * The client compresses `RecipeDocV1` + WebP photo (`zstd`), adds `BLAKE3` integrity, encrypts it with `XChaCha20-Poly1305` using a 256-bit ephemeral key `K` and uploads the opaque blob (`nonce_24 || ciphertext || tag_16`, indistinguishable from random noise) to `POST /v1/share`.
  * The shared link has the form `https://tu-dominio.app/s/{id}#{base64url(K)}`. The PWA downloads the blob and decrypts it in the browser with `wasm-web`.
  * Since Phase 7 the content is a `ShareBundleV1` (from 1 to N recipes, with optional share name and sender), the sender can revoke the link and there are two serverless channels: a `.cocina` file and a direct QR code. Format, HTTP contract and import rules are in [`SHARING_SPEC.md`](./SHARING_SPEC-en.md).
* **Post-Quantum Collaborative Family Mailbox (`X-Wing` KEM):**
  * The owner of the book generates an **`X-Wing`** key pair (`X25519` + `ML-KEM-768` FIPS 203; public key of `1,216` bytes) and registers `{box_id, pubkey, owner_token_hash_b64}` in `POST /v1/mailbox`; the `owner_token` stays on their device and is required to list, download and delete the envelopes.
  * To keep links short and protect against a malicious server (anti-MITM), the invitation has the form `https://tu-dominio.app/m/{box_id}#{base64url(blake3_256(pubkey))}`.
  * Before sending a recipe from the app or `wasm-web`, the client downloads `GET /v1/mailbox/{box_id}/pubkey`, **must verify its `BLAKE3` hash against the `#fragment`**, encapsulates a 256-bit ephemeral key with `X-Wing`, encrypts the compressed recipe with `XChaCha20-Poly1305` bound to `box_id` as AAD and deposits it in `POST /v1/mailbox/{box_id}/items`.
* **Sovereign Backups (`.tar.zst` + `Argon2id`):**
  * Atomic and consistent snapshot of SQLite + the `media/` folder deduplicated by hash (`BLAKE3`/`SHA-256`), optionally encrypted locally with a key derived via **`Argon2id`** + `XChaCha20-Poly1305` (256 bits), exportable to a local file (**iCloud Drive** / **Google Drive**), or to one's own **WebDAV** server (home NAS / Nextcloud).
  * The intermediate copies of the database, which are unencrypted (the `VACUUM INTO` one when exporting and the staging one when restoring over the open database), are written to `<database folder>/.cocinametu-tmp`, with permissions `0700` for the directory and `0600` for the file on Unix, and are deleted when the operation ends, also if it fails. They are not written to the system temporary directory. If the database is in memory, a dedicated `0700` directory inside the temporary one is used, which is deleted with the file. When the app opens, leftovers more than one hour old that a forced close may have left behind are deleted, including those that earlier versions left in the system temporary directory.
  * The WebDAV client (`WebDavBackupClient`, not yet connected to any app) only accepts an `https://` address, or `http://` on the same machine, without user, password, parameters or fragment in the URL. It does not follow redirects, has a maximum connection time of 10 seconds and 10 minutes per request, aborts a download that exceeds 512 MiB, sends the remote file name as a single encoded path segment, and its errors do not include the credentials.
  * The key of a backup or of a password-protected `.cocina` file is derived with Argon2id with 64 MiB of memory, 3 iterations and 1 thread (`Argon2BackupParams::default()`). The parameters are in the file header, so a file created with other parameters can still be opened. The reduced profile `interactive_fast()` (16 MiB, 2 iterations) is only compiled in tests.
  * When a password-protected file is opened, the parameters in its header are checked before running Argon2id: memory between 8 MiB and 128 MiB, 1 to 6 iterations and 1 to 4 threads. Outside those limits the file is rejected with the error `unsupported_backup_params` and no key is derived. Encryption is refused with the same limits.
  * On restore, the decompressed `.tar` cannot exceed 512 MiB and only regular-file entries with path `manifest.json`, `recetario.sqlite` or `media/blobs/<hash>` are accepted. The SQLite auxiliary files (`recetario.sqlite-wal`, `-journal`, `-shm`) are skipped without being read. Any other entry (link, directory, GNU sparse entry or another path) causes the restore to be rejected without modifying the existing data.

### 6.5. Recipe Book Composition and Printing (`crates/book-engine`)
1. **Local Selection and Curation:**
   * The person chooses which recipes go into the book and in which section. If they change nothing, all of them go in, in the sections the engine proposes. `BookOutline::validate_selection` rejects repeated or unknown recipes and sections that are empty or have no title.
   * A base algorithm in Rust groups and scores recipes according to the user's filters (family author, rating, cooking frequency, balance between starters/mains/desserts).
   * If the device has a local LLM, it processes the compact index in batches of <= 50 titles (respecting the ceiling of 4,096 tokens) to propose warm chapter titles and a coherent gastronomic order, and also to normalise abbreviations recipe by recipe without touching the family notes (`author_note`).
2. **Prepress and Typst Compilation on the Device:**
   * Checks the effective resolution of each photo ($\text{DPI} \ge 220$ at actual size in millimetres) and automatically adapts the template if an old photo has low resolution.
   * Compiles `interior.pdf` locally (with a `3mm` bleed, inner *gutter* margin adapted to hardback or spiral binding, widow/orphan control and an automatic alphabetical index by ingredient).
   * Calculates the exact spine thickness from the final number of pages and the paper weight (`paper_ppi`) and compiles `cover.pdf`.
   * Both PDFs come out tagged for screen readers (PDF/UA-1): title, headings, ingredient and step lists, and the recipe name as the alternative text of each photo. If PDF/UA-1 rejects something the person has written, such as an emoji with no glyph in the fonts, the tagged PDF is exported without that standard. Cooking text at 10 pt or more; the rest at 9 pt or more.
3. **Printing and Binding:**
   * **Free Direct Mode:** Exports print-ready PDFs to take to a local bindery or print at home.
   * **1-Click Mode (Optional):** Uploads the two generated PDFs through the `relay-server` to a Print-on-Demand API (e.g. Lulu Print API or Gelato API) after payment in Stripe Checkout.

### 6.6. Recipe Dictation by Voice (`tauri-plugin-local-speech` + `crates/heuristic-nlp`)
**Goal:** that people who are not comfortable typing, especially older people, can save their recipes by saying them aloud. The operating system transcribes and the Rust engine organises.

1. **Guided capture (default):** the app asks three questions, one per screen: *«¿Cómo se llama el plato?»* (What is the dish called?), *«¿Qué lleva y para cuántos es?»* (What goes in it and how many is it for?) and *«¿Cómo se hace?»* (How is it made?). Each answer already indicates which section it belongs to, which avoids having to guess it, and shortens each recording. There is also a **free mode** for telling the whole recipe in one go.
2. **Transcription on the device only:**

   | Platform | Engine | Condition |
   |---|---|---|
   | iOS 26+ | `SpeechAnalyzer` (`SpeechTranscriber` / `DictationTranscriber`) | Spanish available and model installed |
   | Earlier iOS | `SFSpeechRecognizer` with `requiresOnDeviceRecognition = true` | `supportsOnDeviceRecognition == true` |
   | Android 12+ (API 31) | ML Kit GenAI Speech Recognition (beta; supports `es-ES`) | Available on the device |
   | Android 12+ (API 31) | `createOnDeviceSpeechRecognizer` (marked as deprecated) | `isOnDeviceRecognitionAvailable == true` |
   | Others and Web | No dictation: type or scan | — |

   * Each system's default recogniser without a local guarantee is forbidden, because it may send the audio to servers. `EXTRA_PREFER_OFFLINE` is not a sufficient guarantee.
   * The language model may require an initial download by the operating system. The app warns beforehand; afterwards it works offline.
   * The audio is not saved to disk and does not leave the phone. Only the text is kept.
3. **Deterministic normalisation (`heuristic-nlp::dictation`):** converts running text into lines with headers that the existing parser understands. It resolves spoken numbers, chained ingredients, step markers, filler words and self-corrections (*«dos huevos, no, tres»* (two eggs, no, three)).
4. **Structuring:** the normaliser distributes what was said into the same fields that someone typing the recipe fills in (`WrittenRecipe`), and the usual parser analyses each line. There is no length limit. The system LLM takes no part in dictation.
5. **No invented data:** the text is only split and ordered, not completed. What was not said (name, people, ingredients, steps) appears as a question in the review (`review_marks`). Missing quantities are proposed separately (§6.7) and only go into the recipe if the person accepts them.
6. **Mandatory review:** the recipe is not saved without confirmation. The original transcript can be consulted during the review.
7. **Also when correcting:** every field of «Escribirla» (Write it) and of «Corregir la receta» (Correct the recipe) can be dictated. What is dictated there is not saved as a draft.
8. **No loss of work:** each final segment is saved as a draft. A phone call, a long silence or the app closing do not force the person to repeat what was dictated.

```rust
pub enum DictationSection { Title, Ingredients, Steps, Free, Note }

pub struct DictationSegment {
    pub section: DictationSection,
    pub text: String,
    pub confidence: Option<f32>, // Not all engines return it
}

pub struct DictationTranscript {
    pub locale: String,          // "es-ES"
    pub segments: Vec<DictationSegment>,
}
```

### 6.7. Help to Complete the Recipe (`heuristic-nlp::review`)

Goes over a recipe that was typed, dictated, pasted, imported or photographed before saving it, and also when correcting an already saved one. It is deterministic, works offline on mobile and on the web, and uses no LLM.

1. **Text tidying (`tidy`):** capital letters, final full stops, spaces and empty lines. It does not change words or quantities. In a new recipe it is applied automatically, once; in a saved one a button has to be pressed.
2. **Missing quantities (`suggestions`, location `ingredients`):** they come from a table of usual quantities per person, according to the food and the type of dish, multiplied by the number of servings. Ingredients that appear in the steps and not in the list are also proposed.
3. **Missing data in the steps (`suggestions`, location `steps`):** usual cooking time and oven temperature.
4. **Warnings (`advice`):** quantity very high or very low for the servings, impossible temperature, time too short or too long, steps in an order that does not make sense, steps with no action and ingredients that are not used. A warning does not change the recipe or prevent saving it.
   * If no step says how long it takes, the total time is unknown (`RecipeDocV1::total_minutes() == 0`): it is not shown on screen or in the book, and the recipe does not appear when searching for quick dishes.
5. **The person decides:** no suggestion is applied without pressing «Poner» (Add) or «Ponerlo todo» (Add everything), and it can be undone. A food that is not in the table is left without a suggestion.

Contract: `review_recipe(fields, catalog) -> RecipeReview { tidy, untidy, suggestions, advice }` and `apply_suggestions(fields, chosen)`. It is exposed as `cmd_review_recipe` and `cmd_apply_suggestions` (Tauri) and `wasm_review_recipe` and `wasm_apply_suggestions` (web). Suite: `recipe_review_suite`.

---

## 7. Minimal Blind Backend Specification (`crates/relay-server`)

No AI endpoints, no OpenAI/Google/Anthropic keys, no user accounts and no reading of recipes in plain text:

| Method and Path | Function | Data the Server sees |
|---|---|---|
| `POST /v1/share` | Stores an `XChaCha20-Poly1305` encrypted blob (max. 5 MB, with a per-IP upload limit) on the server's local disk | Opaque encrypted bytes + size + TTL + fingerprint of the deletion secret + public title if the sender sends it |
| `GET /v1/share/{id}` | Returns the opaque encrypted blob (can be served from the proxy cache) | Opaque encrypted bytes |
| `DELETE /v1/share/{id}` | Deletes the blob if `BLAKE3(X-Delete-Secret)` matches the stored fingerprint | Deletion secret |
| `GET /s/{id}` | Serves the web page with OpenGraph tags: a generic title, or the public title if the sender sent it | Identifier |
| `POST /v1/mailbox` | Registers a collaborative `box_id` and its `X-Wing` post-quantum public key (`1,216` bytes). At most 10,000 mailboxes; after that, `507 mailbox_limit_reached`. A mailbox with no envelopes is deleted after `SHARE_TTL_DAYS` days without registrations or submissions. Requires the `BLAKE3` fingerprint of the organiser's secret (`400` if missing) | `box_id` + `X-Wing` public key + fingerprint of the secret |
| `GET /v1/mailbox/{box_id}/pubkey` | Delivers the `X-Wing` public key (which the client validates against `#blake3_256(pubkey)`) | `X-Wing` public key (`1,216` bytes) |
| `/v1/spaces` and `/v1/spaces/{id}/…` | Shared mailboxes: member log, join requests and recipes. Routes in `BUZONES_SPEC.md` §5 | Public keys, signed log entries and headers, token hashes, encrypted names and recipes |
| `POST /v1/mailbox/{box_id}/items` | Deposits an `X-Wing` + `XChaCha20-Poly1305` encrypted envelope in the family book mailbox (at most 200 envelopes and 100 MiB per mailbox; after that, `507 mailbox_full`) | Opaque encrypted envelope + size |
| `GET /v1/mailbox/{box_id}/items` | Lists, in pages, the metadata of the pending envelopes in the mailbox (`limit`, `after`); does not return their content. Requires `X-Delete-Secret` (`403` if missing or not matching) | Mailbox secret; identifier, size and dates of each envelope |
| `GET /v1/mailbox/{box_id}/items/{item_id}` | Downloads an encrypted envelope so that the owner can decrypt it locally. Requires `X-Delete-Secret` (`403` if missing or not matching) | Mailbox secret and opaque encrypted envelope |
| `POST /v1/qr/session`, `GET /v1/qr/session/{id}/pubkey`, `POST /v1/qr/session/{id}/approve` and `GET /v1/qr/session/{id}/stream` | Connects a browser to the phone by means of the QR code (§10). The session lives in memory for 120 seconds | Ephemeral `X-Wing` public key and encrypted approval |
| `POST /v1/qr/code` | Opens a typed-code session of 600 seconds. Returns `201` with `session_id`, `code_id` and `ttl_seconds` | Ephemeral `X-Wing` public key |
| `PUT /v1/qr/session/{session_id}/approval-token` | Registers the hash of the approval token, once only (`204`; after that, `409`) | Token hash |
| `GET /v1/qr/code/{code_id}/pubkey` | Delivers the browser's public key to the phone on which the code has been typed (`404` if it does not exist or the browser has not yet registered the token, `410` if it has expired) | First 4 characters of the code |
| `POST /v1/qr/code/{code_id}/approve` | Approves the connection and creates the channel (`403` with a wrong token, `409` if already approved) | Token, encrypted approval and hash of the channel token |
| `POST /v1/print/quote` | Queries the printing + shipping cost through the `PrintProvider` trait (Lulu/Gelato) according to pages, format and destination | Physical metadata of the book (pages, size, country) |
| `POST /v1/print/checkout` | Starts checkout and hands the order to the decoupled `PrintProvider`. With no print shop configured (`PRINT_CHECKOUT_BASE_URL`) it responds `503 print_checkout_unavailable` | Manufacturing metadata and temporary URLs |
| `PUT` / `GET /v1/print/files/{order_id}/{interior\|cover}.pdf` | Stores for 72 hours and serves the PDFs of a print order, verifying their SHA-256 | PDF of the book |
| `DELETE /v1/mailbox/{box_id}/items/{item_id}` | Deletes an envelope already collected if the organiser presents the mailbox secret | Mailbox secret |

---

## 8. Interface Design (Minimalist, Functional and Family-Oriented UI)

* **Aesthetics:** Warm paper `#FAF8F5`, ink `#1C1917`, clear editorial typographic hierarchy, large buttons designed for family members of all ages. Discreet privacy indicator ("100 % en tu dispositivo", 100% on your device).
* **4 Main Views:**
  1. **Recetario (Recipe collection):** A single natural-language search box + one-tap quick filters (*< 20 min*, *Cuchara* (spoon dishes), *Postres de casa* (home-made desserts)).
  2. **Capturar (Capture) (`+`):** *Escanear foto/manuscrito* (Scan photo/manuscript), *Dictar receta* (Dictate recipe), *Pegar enlace web* (Paste web link), *Escribir receta* (Write recipe).
  3. **Recipe Page and Cooking Mode ("Manos Sucias", Dirty Hands):** Smart scaling of servings, clear nutritional breakdown with ingredient coverage, *"Sugerir variante"* (Suggest a variant) button and screen-on mode with large steps and built-in timers.
  4. **Book Studio and Backups:** Layout assistant with a real preview generated by Typst, download of print-ready PDFs and configuration of automatic backup (iCloud / Drive / WebDAV / ZIP).

---

## 9. Phased Implementation Plan for the Agent (Strict Order)

> **Execution rule for the agent:** Using `.unwrap()` or `.expect()` outside tests is forbidden; use `thiserror` in libraries. Do not move on to phase `N+1` until `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` are clean in phase `N`.

* **Phase 1 — Domain, Nutrition Catalogue and Heuristic Parser (`domain`, `db`, `nutrition`, `heuristic-nlp`):**
  * Complete SQLite schema, initial seed of `food_catalog` (with g/ml densities and weights per unit) and `culinary_substitutions`, deterministic nutritional calculation, non-linear scaling and a Rust parser able to structure OCR text of recipes without any LLM.
  * *Verification:* Test suite with 20 real texts of home recipes in Spanish (with measures such as *"1 vaso"* (1 glass), *"2 cdas"* (2 tablespoons), *"pizca"* (pinch)) validating structuring, grams and exact calculation of calories/allergens.
* **Phase 2 — Local Hybrid Search and Web Importer (`local-embed`, `importer`):**
  * Implement `crates/local-embed` generating normalised `FLOAT[256]` vectors (the app connects `DeterministicEmbedder`, based on hashing + culinary concept groups; `CandleBertEmbedder` with `candle` is implemented in the crate without being connected to app startup), connect `recipes_vec` (`BLOB` `f32[256]` with custom scalar functions over a full scan) + `FTS5` with RRF fusion, and implement the `schema.org/Recipe` extractor from HTML.
  * *Verification:* Offline hybrid search tests by concept groups (*"algo caliente para un día de lluvia"* (something hot for a rainy day) finding stews/soups without an exact word match by means of `DeterministicEmbedder`) running in less than 50 ms per query.
* **Phase 3 — Native AI and Security Mobile Plugins (`tauri-plugin-local-ocr`, `tauri-plugin-local-ai`, `tauri-plugin-mobile-security`):**
  * Implement native OCR (`VisionKit` / `ML Kit Text`), a bridge to `FoundationModels` (`@Generable` in Swift) and an Android stub for `ML Kit GenAI` (Gemini Nano in Kotlin, returning `available: false` / `not_implemented` while the SDK is not integrated) with automatic fallback to `heuristic-nlp` if the device is not compatible or exceeds the battery quota, plus biometric identification (the plugin's Keychain/Keystore commands are written, without being connected to the app).
  * *Verification:* Contract tests of the `OnDeviceAssistant` trait simulating the three states (`Available`, `BatteryQuotaExceeded`, `Unavailable`).
* **Phase 4 — Hybrid Post-Quantum E2EE Encryption, Backups, WebAssembly and Blind Relay (`crypto`, `sync-backup`, `wasm-web`, `relay-server`):**
  * `XChaCha20-Poly1305` + `BLAKE3` encryption with the key in the `#fragment`, `X-Wing` (`X25519` + `ML-KEM-768`) post-quantum collaborative mailbox with anti-MITM `#pk_hash` verification, dual `Ed25519` + `ML-DSA-65` signatures, `.tar.zst` snapshots encrypted with `Argon2id` + WebDAV client (this phase's S3 client was removed in Phase 7), clean `wasm32-unknown-unknown` compilation for the PWA and a blind `Axum` micro-server.
  * *Verification:* End-to-end tests of `#key` opacity, `X-Wing` mailbox (including detection of a MITM attack on the public key), hybrid PQ/T signatures, encrypted `.tar.zst` backup and compilation of `wasm-web` for `wasm32-unknown-unknown`.
* **Phase 5 — Svelte 5 + Tauri v2 Interface and Typst Publishing Engine (`ui-shared`, `tauri-app`, `web-pwa`, `book-engine`):**
  * Build the 4 minimalist views, Cooking Mode with *WakeLock* and timers, embedded Typst engine with DPI audit, dynamic spine calculation (`interior.pdf` + `cover.pdf`) and an optional Print-on-Demand connector.
  * *Verification:* Local generation in less than 2 seconds of a test book of 15–20 recipes, verifying exact bleed and spine dimensions in the resulting PDFs.
* **Phase 6 — `cocinametu.es` Web Platform (Public Website + Private Area with Post-Quantum QR Pairing):**
  * Public site in Spanish (`/`, `/s/{id}#key`, `/m/{box_id}#pk_hash`), recipe collection in the browser (`/app`), ephemeral hybrid `X-Wing` QR authentication + dual `Ed25519 + ML-DSA-65` signature, E2EE encrypted differential synchronisation (`/v1/sync/{channel_id}`), device revocation from the phone and unified deployment in `relay-server` + Docker with `CSP`, `COOP/COEP` and `HSTS` headers.
* **Phase 7 — Advanced Self-Hosted and Offline Sharing (`relay-server`, `domain`, `crypto`, `db`, `sync-backup`, `wasm-web`, `ui-shared`, `tauri-app`, `web-pwa`):**
  * Storage on the server's own disk with quota, expiry and periodic purge; revocable links with optional preview; `ShareBundleV1` package of 1 to N recipes; `.cocina` file with optional password; direct QR code; import with detection of duplicates and variants; `ShareSheetBento` and `ImportBundleModal` components. Specified in [`SHARING_SPEC.md`](./SHARING_SPEC-en.md), which also records the deviations and what is pending.
  * *Verification:* `phase7_self_hosted_sharing_suite` (server) and `phase7_sharing_live_http_suite` (two devices against the server on a local port, and channels without a server) suites, plus tests of `domain`, `db`, `crypto`, `sync-backup` and `wasm-web`.
* **Phase 8 — Recipe Dictation by Voice (`tauri-plugin-local-speech`, `heuristic-nlp`, `domain`, `db`, `ui-shared`):**
  * On-device transcription, dictated text normaliser, guided capture with three questions, recoverable draft and review before saving (§6.6). Help to complete the recipe with quantities, times and notices (§6.7).
  * *Verification:* Suite of at least 15 realistic transcriptions in Spanish, contract tests of the simulated plugin and a test in aeroplane mode on a real iPhone and a real Android.
* **Phase 9 — Shared Mailboxes (`crypto`, `relay-server`, `db`, `tauri-app`, `ui-shared`, `web-pwa`):**
  * A common place of recipes for several people: an invitation link that opens the app, acceptance by a person in charge, recipes with an author, a mark in the list, notices inside the app and offline use. Signed membership log and keys per epoch. It replaces the mailbox of Phase 7. Specified in [`BUZONES_SPEC-en.md`](./BUZONES_SPEC-en.md).
  * *Verification:* suites `spaces_suite` (server) and `phase9_spaces_live_http_suite` (several phones against the server on a local port), and a test between a real iPhone and a real Android phone.

---

## 10. `cocinametu.es` Web Architecture and Post-Quantum Pairing (QR or typed code)

The computer connects to the phone in two ways: by taking a picture of the QR code (points 1 and 2) or by typing a 16-character code on the phone, for those who cannot use the camera (point 2 bis). Synchronisation and revocation are the same in both.

1. **No server accounts or passwords in the cloud (Zero-Knowledge Pairing):**
   * The browser (`wasm-web`) generates in RAM an ephemeral **`X-Wing` (`X25519 + ML-KEM-768`, `pk_web` of `1,216` B)** key pair, registers `{ session_id, pk_web }` with `POST /v1/qr/session` (held in the relay's memory with `TTL = 120 s` and per-IP rate limiting; a `session_id` that already has an active session receives `409 qr_session_already_exists`) and subscribes to `GET /v1/qr/session/{id}/stream` (SSE / state streaming).
   * For maximum scanning speed and low visual density, the QR code encodes only:
     `cocinametu://pair?s={session_id}&h={base64url(blake3_256(pk_web))}&c={base64url(secreto)}`
   * `c` is a random 128-bit secret that the browser generates for each session. It is only shown on screen, inside the QR: the browser does not send it in any request and the relay does not receive it. A QR without `c` (previous format) is rejected.
2. **Biometric Approval and Hybrid Signature from the Phone (`tauri-app`):**
   * The phone scans the QR and asks for face, fingerprint or the phone's passcode (`confirm_biometric` of `tauri-plugin-mobile-security`). In the desktop application, where there are no biometrics, it asks on screen before connecting. The confirmation is valid for that QR code and for a single attempt; without it no request is made (with the typed code it is different, point 2 bis). It then downloads `GET /v1/qr/session/{id}/pubkey` and **must verify `BLAKE3(pk_web) == h`** before encapsulating (aborting any MITM substitution attempt by the server).
   * The phone generates a `channel_id` and a symmetric channel key `K_sync` (256 bits) + revocation token, signs the binding `(session_id || h || channel_id)` with its hybrid **`Ed25519 + ML-DSA-65` (FIPS 204)** key pair, encrypts the approval with `XChaCha20-Poly1305` using a key derived from the secret `c` (`BLAKE3 derive_key`, with `session_id` and `h` as authenticated data), encapsulates the result with `X-Wing` to `pk_web` and deposits both the approval (`POST /v1/qr/session/{id}/approve`) and the initial snapshot/delta encrypted with `XChaCha20-Poly1305` in `POST /v1/sync/{channel_id}`.
   * **What authenticates the approval.** The browser only accepts an approval that decrypts with the key derived from `c`, that is, one created by whoever has read the QR. The relay knows `session_id` and `pk_web`, but not `c`, so it cannot fabricate a valid approval; it can, however, prevent the pairing (by not delivering the approval or by delivering an invalid one). The phone's hybrid signature does not authenticate the approval: the public key with which it is verified travels inside the approval itself and the browser does not know it beforehand. The browser checks that the signature is correct, but does not keep that key or use it afterwards.
   * If the browser loses the `stream` connection and opens it again, the relay delivers to it the approval that arrived in the meantime. This also applies to the typed code.

   **2 bis. Typed code (`crates/crypto/src/typed_code.rs`, `crates/relay-server/src/qr_sync.rs`):**
   * **Format.** 16 characters of Crockford's base32 alphabet in 4 groups of 4. The first 4 are the `code_id`, which the relay assigns at random and which is not repeated among open sessions. The other 12 are a 60-bit secret that Wasm generates in the browser and that is not sent in any request. When reading it, upper/lower case, spaces and hyphens do not matter; `O` counts as `0`, and `I` and `L` as `1`. Any other character is rejected.
   * **Pairing secret.** 16 bytes of `Argon2id` v1.3 (`m = 65536 KiB`, `t = 4`, `p = 1`). The password is the 12 characters once normalised; the salt is `"cocinametu typed code pairing v1 argon2id salt|" + code_id + "|" + BLAKE3(pk_web)`, so it depends on the browser's public key.
   * **Approval.** It is the same as the QR one with its own labels in the header, the key, the authenticated data and the signature (`CMTTCP01` instead of `CMTQRP02`), so that an approval from one method does not work in the other.
   * **Approval token.** Both ends derive from the secret, with `BLAKE3 derive_key` and a context of its own, a token that the phone presents in the body of the approval. The browser registers its hash before showing the code; until then the relay responds `404` to that code. A wrong token receives `403` and does not use up the session.
   * **Confirmation on the phone.** The phone downloads the public key to resolve the code and then asks for the same confirmation as with the QR; without it, it does not send the approval. The confirmation is tied to that code and is valid for one attempt. The secret does not pass to TypeScript: the interface receives an opaque reference. The approval is sent only to the server that delivered the public key.
   * **Limits.** 600 seconds and single use (the QR remains at 120 seconds). At most 20 open sessions per address (`/64` in IPv6), after that `429`; and 10,000 in total, after that `507`.
   * **What it protects and what it does not.** A relay that changed the public key would have to guess the 60-bit secret, with one `Argon2id` per attempt: this is a smaller margin than the 128 bits of the QR. The token hash allows secrets to be tested offline at that same cost, but a correct guess does not open the approval, which is encapsulated to the browser's key. No encryption prevents someone from persuading another person to type a code that is not theirs: that is why the screen warns against typing a code received from someone and the confirmation is mandatory. As with the QR, the relay also serves the web code, and it has to be trusted for that.
3. **Opaque Differential Synchronisation and Revocation:**
   * The encrypted deltas travel through `/v1/sync/{channel_id}` (`POST` / `GET`) as opaque ephemeral blobs authenticated with `XChaCha20-Poly1305`.
   * **Channel token.** Both requests require the `X-Sync-Token` header. The token is derived from `K_sync` and `channel_id` with `BLAKE3 derive_key` and a context of its own (`crates/crypto`, `SyncChannelKey::channel_token_b64`), so that both ends compute it and nobody else does; the server cannot obtain the encryption key from it. The phone registers `sync_token_hash_b64 = base64url(BLAKE3(token))` in `POST /v1/qr/session/{id}/approve` (mandatory field) and the server compares in constant time. Without the header it responds `403 missing_sync_token`; with another value, `403 invalid_sync_token`, also if the channel is revoked. Knowing the `channel_id` is not enough to read the queue or to write to it. The browser obtains the token from Wasm (`wasm_active_sync_channel_token`); `K_sync` does not pass to TypeScript.
   * Each delta carries the sender (`sender`: `mobile` or `web`) and a counter per sender and channel (`sequence`) that increases from 1; the phone's initial snapshot uses 1. The authenticated data is `cocinametu-sync-v2:{channel_id}:{sender}`. Deltas in the previous format are not accepted.
   * The receiver (`accept_sync_delta`, `crates/crypto`) rejects deltas that it created itself and those whose counter is not greater than the last one accepted. If the counter jumps by more than one, it accepts the delta and reports how many are missing (`skipped` on the web, `skipped_deltas` in the application). The `seq` that the server assigns is only used for the `after_seq` parameter.
   * The application stores the counters in SQLite (`sync_delta_counters`). The browser keeps them only in memory, for as long as the paired session lasts.
   * From the phone's settings the user can list their paired browsers and revoke any of them instantly (`DELETE /v1/sync/{channel_id}` authenticated with `BLAKE3(revoke_secret)`).
   * The app marks a browser as revoked only when the relay responds `2xx` or `404` to that `DELETE`. Without a network or with any other response, the revocation remains **pending**: it is saved, the list distinguishes it (`revocation_pending`), the app stops publishing and downloading on that channel and requests it again when opened and at the next pairing, revocation or synchronisation. If the stored address is not an allowed origin, the secret is not sent and the browser is revoked only on the device.
   * When pairing, the browser is added to the list only when `/approve` responds `2xx`.
   * The list of paired browsers is stored in the app's SQLite database (`linked_browsers` table): channel, label, relay address, date, status (including pending revocation), revocation secret, channel key and last published and downloaded sequences. It is loaded when the app is opened, so a browser can be listed and revoked after the app has been closed. The revocation secret and the channel key are stored in the same way as the deletion secrets of shared links: unencrypted inside the app's database.
   * The phone's hybrid signing key pair is generated at each startup and is not stored: the browser verifies the signature with the key that arrives inside the approval itself and does not compare it with any previous one.
4. **Web Routes (`apps/web-pwa` served by `crates/relay-server`):**
   * `/` — Home page with a single goal, installing the application; the technical information is separate, at `/tecnico` (`UI_SPEC.md` §6).
   * `/privacidad` and `/aviso-legal` — Owner of the service, data it processes and retention periods. Linked at the foot of all public pages.
   * `/s/{id}#key` — Public E2EE viewer with non-linear scaling, 3 nutritional rings, Cooking Mode with `WakeLock` and export.
   * `/m/{box_id}#pk_hash` — Public collaborative mailbox with `X-Wing` post-quantum encryption in the browser for sending written recipes to the family book, without installing anything. It does not accept photos. The name of the sender, if given, goes in the note of the recipe.
   * `/app` — Three-column Desktop Bento private workspace with two explicit persistence modes in the browser:
     * **`remember_encrypted` («Guardar mis recetas aquí», Save my recipes here):** default mode when the browser has persistent storage; saves the recipes and the links sent (with their deletion secret) in OPFS (with IndexedDB as a fallback). The file is wrapped with a key that is stored in `localStorage`, in the same browser, so it **does not protect the recipes** against anyone who can read the browser profile: the interface does not call it encrypted and warns against using it on a shared computer. The pairing with the phone (`channel_id`, `K_sync` and revocation hash) is not saved: after reloading, the web app keeps the recipes but has to be paired again, and a revocation made from the phone after reloading no longer deletes the recipes saved in that browser.
     * **`ephemeral_ram` («Borrarlas de aquí», Delete them from here / ephemeral session in RAM):** keeps the recipes only in RAM (cleared with `zeroize` on `pagehide`), deletes any previous vault when activated, shows a visible notice in the PWA status bar with quick access to exporting `.cocina` or activating `remember_encrypted`, and registers an exit confirmation (`beforeunload`) only when there are recipes in memory in this mode.
   * `POST /v1/web/logout` — Log-out of the web app: responds `204` with `Clear-Site-Data: "cookies", "storage", "cache"`. Only to requests that come from the web app itself (`Sec-Fetch-Site: same-origin` or, if the browser does not send it, an `Origin` whose host matches `Host`); any other receives `403` without that header, so that another site cannot delete the data stored in the browser of someone who visits it.
