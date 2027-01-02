# SPEC.md — Recetario Familiar Local-First & Zero-Cloud-AI (iOS, Android, Web & Print)

## 1. Visión y Principios Innegociables
Aplicación multiplataforma (iOS, Android y Web minimalista) para digitalizar, analizar nutricionalmente, mejorar, compartir e imprimir libros de recetas familiares **sin depender de APIs de IA externas ni pagar tokens en la nube**.

### Reglas Arquitectónicas para el Agente de Código
1. **Zero-Cloud-AI (IA 100 % en el dispositivo):** Prohibido integrar clientes hacia OpenAI, Anthropic, Gemini Cloud o cualquier LLM remoto. Todo procesamiento de lenguaje, visión y búsqueda ocurre localmente en el teléfono o navegador.
2. **Local-First estricto:** La fuente de verdad es un archivo SQLite local en el dispositivo. La app funciona offline para escaneo, estructuración, búsqueda semántica, cálculo nutricional, sugerencias y generación de PDFs de imprenta.
3. **Núcleo único en Rust (`core`):** Lógica de negocio, validación, parser heurístico de respaldo, motor de vectores locales (`DeterministicEmbedder` activo en la app; `CandleBertEmbedder` con `candle` disponible en el crate), SQLite, cálculo nutricional, motor de reglas culinarias y maquetación editorial (`typst`) viven en crates de Rust compartidos.
4. **Degradación elegante en hardware antiguo:** Si un teléfono no dispone de NPU/LLM del sistema operativo (Apple `FoundationModels` o Android `Gemini Nano / AICore`), la app degrada automáticamente al **Parser Determinista de Recetas en Rust** + **Motor de Reglas Culinarias** sin bloquear ninguna funcionalidad.
5. **Backend reducido a infraestructura ciega ("Dumb Relay"):** El micro-servidor en Rust (`Axum`) no procesa texto ni IA. Solo almacena blobs cifrados opacos en el disco del propio servidor (sin Cloudflare R2 ni S3) para compartir enlaces familiares y, opcionalmente, tramita pedidos físicos contra una API de impresión bajo demanda (Print-on-Demand).
6. **Privacidad de extremo a extremo Híbrida Post-Cuántica (PQ/T E2EE):** Las recetas compartidas por enlace se comprimen (`zstd`), autentican (`BLAKE3`) y cifran en el cliente con `XChaCha20-Poly1305` (256 bits, cuántico-resistente) enviando la clave en el fragmento `#key` (que por estándar HTTP nunca viaja al servidor). Los buzones familiares colaborativos emplean encapsulación híbrida post-cuántica **`X-Wing`** (`X25519` + `ML-KEM-768` FIPS 203) con verificación anti-MITM del hash `BLAKE3` de la clave pública en el `#fragment`, y los paquetes firmados exigen firmas duales **`Ed25519` + `ML-DSA-65`** (FIPS 204), 100 % en Rust puro compatible con `wasm32-unknown-unknown`, iOS y Android.

---

## 2. Stack Tecnológico Seleccionado

* **Monorepo Workspace:** Cargo workspace (Rust Edition 2021/2024) + pnpm workspace (Frontend).
* **Shell Multiplataforma (iOS / Android / Desktop):** **Tauri v2**.
* **Frontend UI (Móvil + Web):** **Svelte 5** (Runes) + TypeScript estricto + CSS limpio de inspiración editorial.
* **Arquitectura de IA en el Dispositivo (3 pilares locales):**
  1. **OCR Nativo del Sistema:** `VisionKit` (`VNRecognizeTextRequest` en iOS) y `Google ML Kit Text Recognition v2` (bundled en Android; el reconocimiento ocurre en el dispositivo, y el envío de datos de diagnóstico del SDK a Google está desactivado en el manifiesto del plugin). En Web/Desktop sin OCR nativo: fallback ligero con `ocrs` (motor OCR escrito en Rust puro compilable a Wasm) o entrada de texto/URL.
  2. **LLM Local del Sistema Operativo (`tauri-plugin-local-ai`):**
     * **iOS (iOS 26+ con Apple Intelligence):** Framework `FoundationModels` (`SystemLanguageModel` con `@Generable` para salida estructurada JSON tipada).
     * **Android (dispositivos compatibles con AICore):** `ML Kit GenAI APIs` (`GenerativeModel` sobre **Gemini Nano** en local, gestionando cuotas de batería del sistema; actualmente el puente Android es un stub que devuelve `available: false` con motivo `not_implemented` hasta integrar la dependencia GenAI).
     * **Fallback Universal (Móviles antiguos y Web):** `crates/heuristic-nlp` en Rust (segmentador léxico de ingredientes, cantidades, unidades, tiempos y temperaturas + motor experto de mejoras culinarias).
  3. **Vectores Conceptuales y Semánticos Locales (`crates/local-embed`):** La aplicación ejecuta en producción **`DeterministicEmbedder`** (hash léxico de términos + doce grupos conceptuales culinarios en Rust puro, 0 MB de descarga, vectores normalizados `FLOAT[256]`), garantizando compatibilidad determinista entre plataformas sin requerir pesos externos. El crate `crates/local-embed` incluye además `CandleBertEmbedder` (`candle-core` + `candle-transformers` para modelos BERT con truncado Matryoshka a `256` dimensiones), implementado en la librería pero no conectado al arranque de la app.
* **Persistencia Local:** `rusqlite` (`bundled`) + **FTS5** (búsqueda léxica) + tabla `recipes_vec` (`BLOB` IEEE-754 LE de 256 valores `f32`, formato compatible para una futura adopción de `sqlite-vec` sin migrar datos) consultada mediante recorrido completo con las funciones escalares propias en Rust `vec_cosine_similarity` y `vec_distance_cosine`.
* **Motor Editorial / PDF:** **`typst`** + **`typst-pdf`** embebidos en Rust para generar `interior.pdf` y `cover.pdf` en local.
* **Backups Soberanos:** Snapshots comprimidos `.tar.zst` exportables a iCloud Drive / Google Drive (selector nativo del sistema) y **WebDAV** (Nextcloud/NAS local).
* **Backend Mínimo ("Blind Relay"):** Rust + `axum` + `tokio` + `rustls`, con almacén en disco local (`DATA_DIR` + `index.sqlite`) y limitador de peticiones propio. Sin `aws-sdk-s3`, Cloudflare R2 ni `tower-governor`.

---

## 3. Estructura del Monorepo

```text
recetario/
├── Cargo.toml                  # Workspace raíz de Rust
├── package.json                # Workspace de frontend (pnpm)
├── SPEC.md                     # Este documento
├── crates/
│   ├── domain/                 # Tipos puros, serde schemas, validación, escalado no lineal
│   ├── db/                     # SQLite, migraciones, FTS5, tabla vectorial recipes_vec (BLOB f32[256]), dataset nutricional
│   ├── local-embed/            # Vectores locales 256d: DeterministicEmbedder (activo en la app) + CandleBertEmbedder (opcional en el crate)
│   ├── heuristic-nlp/          # Parser determinista ES/EN de ingredientes/pasos + motor culinario
│   ├── nutrition/              # Motor determinista de cálculo nutricional, conversión a gramos y alérgenos
│   ├── importer/               # Parser HTML schema.org/Recipe + limpiador de salida OCR
│   ├── crypto/                 # E2EE híbrido PQC en Rust puro: XChaCha20-Poly1305, BLAKE3, X-Wing (X25519+ML-KEM-768), Ed25519+ML-DSA-65, Argon2id
│   ├── book-engine/            # Curador algorítmico/local, plantillas Typst, DPI check y PDF
│   ├── sync-backup/            # Snapshots .tar.zst, WebDAV, archivos .cocina, buzón familiar cifrado
│   ├── wasm-web/               # Bindings wasm-bindgen para ejecución 100% local en navegador
│   └── relay-server/           # Backend mínimo ciego en Axum (enlaces y buzones en disco local + Print-on-Demand)
├── apps/
│   ├── ui-shared/              # Componentes Svelte 5 (Modo Cocina, Editor, Buscador, Estudio Libro)
│   ├── tauri-app/              # Contenedor Tauri v2 (iOS, Android, Desktop)
│   │   ├── src-tauri/          # Orquestador Rust entre plugins nativos y crates del dominio
│   │   └── plugins/
│   │       ├── tauri-plugin-local-ocr/        # Swift VisionKit / Kotlin ML Kit Text
│   │       ├── tauri-plugin-local-ai/         # Swift FoundationModels / Kotlin ML Kit GenAI (Nano)
│   │       ├── tauri-plugin-local-speech/     # Dictado local: Swift Speech / Kotlin ML Kit GenAI Speech (Fase 8)
│   │       └── tauri-plugin-mobile-security/  # FaceID/BiometricPrompt, WakeLock, menú de enviar (bóveda sin conectar)
│   └── web-pwa/                # Web minimalista familiar (ui-shared + wasm-web)
└── assets/
    ├── nutrition_seed.sqlite   # Catálogo semilla compacto (163 alimentos + 30 sustituciones, generado por crates/seed-builder)
    ├── models/                 # Modelo de embeddings cuantizado (~25 MB) y vocabulario tokenizer.json
    └── typst_templates/        # Plantillas editoriales (clásica familiar, moderna, espiral)
```

---

## 4. Modelo de Datos Local (SQLite)

Fechas en Unix timestamp UTC (`INTEGER`). Identificadores en **UUIDv7**.

```sql
-- 1. Tabla principal de recetas
CREATE TABLE recipes (
    id TEXT PRIMARY KEY,                      -- UUIDv7
    slug TEXT NOT NULL,
    title TEXT NOT NULL,
    author_note TEXT,                         -- Historia o truco familiar ("El toque de la abuela")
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
    nutrition_per_serving_json TEXT,          -- JSON cacheado calculado determinísticamente
    times_cooked INTEGER NOT NULL DEFAULT 0,
    family_rating INTEGER,                    -- 1..5
    raw_json TEXT NOT NULL,                   -- RecipeDocV1 completo serializado
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
);

-- 2. Ingredientes normalizados
CREATE TABLE recipe_ingredients (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL,
    display_text TEXT NOT NULL,               -- Ej: "2 cucharadas soperas de AOVE"
    canonical_food_id TEXT,                   -- FK lógica a food_catalog
    quantity_value REAL,                      -- Ej: 2.0
    quantity_unit TEXT,                       -- Ej: "tbsp"
    normalized_grams REAL,                    -- Ej: 27.0 (calculado por tabla de densidades/medidas caseras)
    scaling_mode TEXT NOT NULL DEFAULT 'linear', -- 'linear', 'sublinear_spice', 'fixed_frying', 'leavening'
    optional INTEGER NOT NULL DEFAULT 0
);

-- 3. Pasos de preparación
CREATE TABLE recipe_steps (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    step_number INTEGER NOT NULL,
    instruction TEXT NOT NULL,
    timer_seconds INTEGER,
    temperature_celsius INTEGER
);

-- 4. Multimedia local
CREATE TABLE recipe_media (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    local_rel_path TEXT NOT NULL,
    width_px INTEGER NOT NULL,
    height_px INTEGER NOT NULL,
    sha256_hash TEXT NOT NULL,
    is_cover INTEGER NOT NULL DEFAULT 0
);

-- 5. Catálogo nutricional + densidades culinarias (por 100g de porción comestible)
CREATE TABLE food_catalog (
    food_id TEXT PRIMARY KEY,
    name_es TEXT NOT NULL,
    aliases_es TEXT NOT NULL,                 -- Sinónimos ("AOVE,aceite de oliva,aceite virgen")
    density_g_per_ml REAL DEFAULT 1.0,        -- Ej: aceite=0.91, harina=0.55, miel=1.42 (convierte tazas/cucharadas a gramos sin IA)
    avg_unit_weight_g REAL,                   -- Peso medio por unidad si aplica (ej: 1 huevo M = 55g, 1 diente ajo = 5g)
    culinary_role TEXT NOT NULL,              -- 'fat', 'sweetener', 'flour', 'protein', 'vegetable', 'spice', 'dairy', 'liquid'
    flavor_contribution_json TEXT NOT NULL,   -- Aporte base al perfil de sabor (para inferencia determinista de sabor)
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

-- 6. Tabla de sustituciones culinarias verificadas (para sugerencias de mejora sin depender de nube)
CREATE TABLE culinary_substitutions (
    id TEXT PRIMARY KEY,
    target_goal TEXT NOT NULL,                -- 'lower_fat', 'gluten_free', 'vegan', 'boost_umami', 'reduce_sugar'
    from_food_id TEXT,                        -- Ingrediente o rol origen
    from_culinary_role TEXT,
    replacement_text_es TEXT NOT NULL,        -- Ej: "Sustituir mitad de la nata por yogur griego natural o leche evaporada"
    gram_ratio REAL NOT NULL DEFAULT 1.0,
    technique_note_es TEXT                    -- Ej: "Añadir fuera del fuego para evitar que se corte"
);

-- 7. Índice léxico FTS5
CREATE VIRTUAL TABLE recipes_fts USING fts5(
    recipe_id UNINDEXED,
    title,
    ingredients_text,
    author_note,
    tags_text,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- 8. Tabla vectorial local (256 dimensiones f32 IEEE-754 LE generadas por crates/local-embed, aplicada en migrations_v2.sql; formato compatible con una futura adopción de sqlite-vec)
CREATE TABLE IF NOT EXISTS recipes_vec (
    recipe_id TEXT PRIMARY KEY REFERENCES recipes(id) ON DELETE CASCADE,
    embedding BLOB NOT NULL
);

-- 9. Proyectos de Libros de Recetas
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

## 5. Contratos de Dominio e Interfaz de IA Local en Rust

### 5.1. Estructura Canónica de Receta (`crates/domain`)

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
    pub cook_minutes: u16, // prep_minutes + cook_minutes <= 65.535; `validate()` rechaza una suma mayor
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
    FixedFrying,     // mantiene base y muestra aviso culinario en UI
}
```

### 5.2. Contrato del Plugin Nativo `tauri-plugin-local-ai`

 Los modelos integrados en móviles suelen tener ventanas de contexto reducidas (típicamente ~4.096 tokens por sesión en `FoundationModels` y límites similares más cuotas de batería en `Gemini Nano`). Por tanto, **queda prohibido enviarles prompts largos o recetas múltiples de golpe**.

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LocalAiCapability {
    AppleFoundationModels, // iOS 26+ con Apple Intelligence activo
    AndroidGeminiNano,     // Android con AICore / ML Kit GenAI descargado
    Unavailable(String),   // Hardware antiguo, desactivado por usuario o Web
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LocalAiError {
    NotSupported,
    BatteryQuotaExceeded,  // Específico de Android AICore: activar fallback heurístico inmediato
    ContextWindowExceeded, // > ~3.500 tokens de entrada+salida
    SchemaValidationFailed(String),
}

pub trait OnDeviceAssistant {
    fn capability(&self) -> LocalAiCapability;
    /// Máximo 2.500 caracteres de entrada OCR limpia -> devuelve borrador estructurado
    fn structure_ocr_recipe(&self, clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError>;
    /// Redacta o pulimenta sugerencias partiendo de las sustituciones deterministas ya calculadas
    fn polish_improvement_tips(&self, recipe: &RecipeDocV1, rule_hints: &[String]) -> Result<Vec<String>, LocalAiError>;
    /// Ordena un lote compacto (máx. 60 líneas "id|título|categoría") en capítulos para el libro
    fn organize_book_chapters(&self, compact_catalog: &str, user_theme: &str) -> Result<BookOutline, LocalAiError>;
}
```

---

## 6. Pipelines 100 % Locales Detallados

### 6.1. Escaneo, Importación y Clasificación en Cascada (Coste 0 €)
1. **Importación por URL (`crates/importer`):**
   * Descarga el HTML directamente desde el dispositivo y extrae `application/ld+json` (`schema.org/Recipe`) o microdatos. No requiere siquiera despertar la NPU del teléfono.
2. **Escaneo de Foto / Libro / Manuscrito:**
   * **Paso 1 (OCR Nativo):** `VisionKit` (iOS) o `ML Kit Text Recognition` (Android) extrae bloques de texto con sus coordenadas espaciales `(x, y, width, height)` para no mezclar columnas de ingredientes con columnas de preparación.
   * **Paso 2 (Intento con LLM del Sistema Operativo):**
     * Si `capability()` es `AppleFoundationModels` (usando `@Generable` en Swift) o `AndroidGeminiNano` (usando prompt estructurado corto en Kotlin), el modelo convierte el texto OCR en `RecipeDocV1` en ~1–3 segundos.
   * **Paso 3 (Fallback Determinista en Rust — `crates/heuristic-nlp`):**
     * Si el teléfono es antiguo o Android reporta `BatteryQuotaExceeded`, entra el parser en Rust:
       * Detecta líneas de ingredientes mediante gramática PEG/regex de cantidades (`1/2`, `250 g`, `2 cdas`, `una pizca de`) y coincidencias contra `food_catalog`.
       * Extrae tiempos (`25 min`, `media hora` -> `timer_seconds`) y temperaturas (`180 ºC`, `horno fuerte`) en los párrafos de pasos.
       * Infiere el `FlavorProfile` y la categoría sumando los pesos relativos de `flavor_contribution_json` del catálogo local.
   * **Paso 4 (Revisión Rápida en UI):** Abre siempre la tarjeta pre-rellenada para que el usuario confirme o retoque en 5 segundos antes de guardar.

### 6.2. Análisis Nutricional y Conversión de Medidas sin Alucinaciones (`crates/nutrition`)
Ningún LLM (ni local ni remoto) realiza operaciones matemáticas nutricionales:
1. **Normalización a gramos determinista:**
   * Si la receta ya está en `g` o `kg`, conversión directa.
   * Si está en volumen casero (`cucharada` = 15 ml, `cucharadita` = 5 ml, `vaso/taza` = 240 ml), Rust multiplica el volumen por `density_g_per_ml` del ingrediente en `food_catalog` (ej. 1 taza de harina = $240 \times 0.55 = 132\text{ g}$; 1 cucharada de AOVE = $15 \times 0.91 = 13.6\text{ g}$).
   * Si está en unidades (`2 huevos`, `3 dientes de ajo`), multiplica por `avg_unit_weight_g`.
2. **Suma exacta de macronutrientes y alérgenos:**
   $$\text{Macro}_{\text{ración}} = \frac{1}{\text{servings\_base}} \sum_{i=1}^{n} \left( \frac{\text{gramos}_i}{100.0} \times \text{Macro}_{100\text{g}, i} \right)$$
3. **Sugerencias de Mejora Híbridas (Motor Experto + Redacción Local):**
   * Al pulsar *"Hacer más ligera"*, *"Sin gluten"*, *"Potenciar umami"* o *"Reducir azúcar"*, Rust cruza los ingredientes de la receta con la tabla verificada `culinary_substitutions` e identifica dónde viene el exceso calórico o el alérgeno real (ej. *"El 62 % de la grasa saturada proviene de los 200 ml de nata"*).
   * Si el móvil tiene LLM local activo, le pasa esos hechos verificados en un prompt de 300 tokens solo para redactar una sugerencia natural adaptada a los pasos del plato; si no hay LLM local, muestra directamente las tarjetas de sustitución técnica verificada. Se guarda como **Variante** sin sobrescribir el original.

### 6.3. Búsqueda en Lenguaje Directo 100 % en el Dispositivo (`crates/local-embed` + `crates/db`)
Para consultas como *"cena ligera con pescado o verdura en menos de 25 minutos con toque picante"*:
1. **Extractor de filtros explícitos en Rust (< 1 ms):** Convierte restricciones duras a cláusulas SQL (`total_minutes <= 25`, `spicy >= 2`, banderas dietéticas como `sin gluten` / `vegetariano`).
2. **Vectorización determinista local (`DeterministicEmbedder`):** Al guardar una receta (y al escribir una búsqueda), la aplicación usa `DeterministicEmbedder` de `crates/local-embed` para generar un vector normalizado `FLOAT[256]` (hash de términos + clústeres conceptuales culinarios) en sub-milisegundos sin descargar modelos externos (el motor neuronal `CandleBertEmbedder` permanece disponible en el crate pero no conectado a la app).
3. **Fusión Híbrida RRF (`Reciprocal Rank Fusion`):** Cruza los resultados de `recipes_fts` (BM25 léxico) y `recipes_vec` (tabla de `BLOB` de 256 valores `f32` evaluada mediante recorrido completo con las funciones escalares propias en Rust `vec_cosine_similarity` y `vec_distance_cosine`) aplicando los filtros SQL. Sin red y consistente entre iOS, Android y Web; como límite conocido, el coste vectorial crece linealmente con el número de recetas (asumible en recetarios familiares de cientos de entradas) y el formato binario permite adoptar `sqlite-vec` más adelante sin migrar datos.

### 6.4. Seguridad Biométrica, Compartición Cifrada Post-Cuántica y Backups
* **Biometría, Passkeys y Firmas Híbridas PQ/T:**
  * La aplicación del móvil puede pedir cara, huella o código para abrirse. No guarda claves en iOS Keychain ni en Android Keystore: el plugin `tauri-plugin-mobile-security` tiene esas órdenes, pero la app no las llama y la clave del buzón se guarda en SQLite. La web no usa WebAuthn ni protege con una clave lo que guarda en el navegador (§10). Emparejamiento/paquetes firmados mediante **firma digital híbrida `Ed25519` + `ML-DSA-65` (FIPS 204)** exigiendo que ambas mitades sean válidas. Las claves, los secretos de borrado y de revocación y las contraseñas que guardan los tipos de Rust (`BackupProtection`, `WebDavConfig`) se limpian de la memoria con `zeroize` al destruirse, y su `Debug` no las imprime. Una contraseña que llega desde la interfaz como texto (argumento de una orden de Tauri o de una función de `wasm-web`) no se limpia hasta que pasa a uno de esos tipos.
* **Compartición Directa E2EE (`#key`) sobre Almacenamiento Estático:**
  * El cliente comprime `RecipeDocV1` + foto WebP (`zstd`), añade integridad `BLAKE3`, lo cifra con `XChaCha20-Poly1305` usando una clave efímera `K` de 256 bits y sube el blob opaco (`nonce_24 || ciphertext || tag_16`, indistinguible de ruido aleatorio) a `POST /v1/share`.
  * El enlace compartido tiene la forma `https://tu-dominio.app/s/{id}#{base64url(K)}`. La PWA descarga el blob y lo descifra en el navegador con `wasm-web`.
  * Desde la Fase 7 el contenido es un `ShareBundleV1` (de 1 a N recetas, con nombre de envío y remitente opcionales), el emisor puede anular el enlace y existen dos canales sin servidor: archivo `.cocina` y código QR directo. Formato, contrato HTTP y reglas de importación en [`SHARING_SPEC.md`](./SHARING_SPEC.md).
* **Buzón Familiar Colaborativo Post-Cuántico (`X-Wing` KEM):**
  * El propietario del libro genera un par de claves **`X-Wing`** (`X25519` + `ML-KEM-768` FIPS 203; clave pública de `1.216` bytes) y registra `{box_id, pubkey, owner_token_hash_b64}` en `POST /v1/mailbox`; el `owner_token` queda en su dispositivo y es necesario para listar, descargar y borrar los sobres.
  * Para mantener enlaces cortos y proteger frente a un servidor malicioso (anti-MITM), la invitación tiene la forma `https://tu-dominio.app/m/{box_id}#{base64url(blake3_256(pubkey))}`.
  * Antes de enviar una receta desde la app o `wasm-web`, el cliente descarga `GET /v1/mailbox/{box_id}/pubkey`, **verifica obligatoriamente su hash `BLAKE3` contra el `#fragment`**, encapsula una clave efímera de 256 bits con `X-Wing`, cifra la receta comprimida con `XChaCha20-Poly1305` vinculada a `box_id` como AAD y la deposita en `POST /v1/mailbox/{box_id}/items`.
* **Copias de Seguridad Soberanas (`.tar.zst` + `Argon2id`):**
  * Snapshot atómico y consistente de SQLite + carpeta `media/` deduplicada por hash (`BLAKE3`/`SHA-256`), opcionalmente cifrado localmente con clave derivada vía **`Argon2id`** + `XChaCha20-Poly1305` (256 bits), exportable a archivo local (**iCloud Drive** / **Google Drive**), o servidor propio **WebDAV** (NAS doméstico / Nextcloud).
  * Las copias intermedias de la base de datos, que van sin cifrar (la de `VACUUM INTO` al exportar y la de preparación al restaurar sobre la base abierta), se escriben en `<carpeta de la base>/.cocinametu-tmp`, con permisos `0700` para el directorio y `0600` para el archivo en Unix, y se borran al terminar la operación, también si falla. No se escriben en el directorio temporal del sistema. Si la base está en memoria se usa un directorio propio `0700` dentro del temporal, que se borra con el archivo. Al abrir la app se borran los restos de más de una hora que hubiera dejado un cierre forzado, incluidos los que las versiones anteriores dejaban en el temporal del sistema.
  * El cliente WebDAV (`WebDavBackupClient`, todavía no conectado a ninguna app) solo acepta una dirección `https://`, o `http://` en la misma máquina, sin usuario, contraseña, parámetros ni fragmento en la URL. No sigue redirecciones, tiene 10 segundos de tiempo máximo de conexión y 10 minutos por petición, corta una descarga que supere 512 MiB, envía el nombre del archivo remoto como un único segmento de ruta codificado y sus errores no incluyen las credenciales.
  * La clave de una copia o de un archivo `.cocina` con contraseña se deriva con Argon2id con 64 MiB de memoria, 3 iteraciones y 1 hilo (`Argon2BackupParams::default()`). Los parámetros van en la cabecera del archivo, así que un archivo creado con otros parámetros se sigue abriendo. El perfil reducido `interactive_fast()` (16 MiB, 2 iteraciones) solo se compila en tests.
  * Al abrir un archivo con contraseña, los parámetros de su cabecera se comprueban antes de ejecutar Argon2id: memoria entre 8 MiB y 128 MiB, de 1 a 6 iteraciones y de 1 a 4 hilos. Fuera de esos límites el archivo se rechaza con el error `unsupported_backup_params` y no se deriva ninguna clave. Con los mismos límites se rechaza cifrar.
  * Al restaurar, el `.tar` descomprimido no puede superar 512 MiB y solo se admiten entradas de tipo archivo regular con ruta `manifest.json`, `recetario.sqlite` o `media/blobs/<hash>`. Los archivos auxiliares de SQLite (`recetario.sqlite-wal`, `-journal`, `-shm`) se saltan sin leerlos. Cualquier otra entrada (enlace, directorio, entrada dispersa de GNU u otra ruta) hace que la restauración se rechace sin modificar los datos existentes.

### 6.5. Confección e Impresión de Libros de Recetas (`crates/book-engine`)
1. **Selección y Curaduría Local:**
   * La persona elige qué recetas van en el libro y en qué apartado. Si no cambia nada, van todas en los apartados que propone el motor. `BookOutline::validate_selection` rechaza recetas repetidas o desconocidas y apartados vacíos o sin título.
   * Algoritmo base en Rust agrupa y puntúa recetas según filtros del usuario (autor familiar, valoración, frecuencia de cocinado, equilibrio entre entrantes/principales/postres).
   * Si el dispositivo dispone de LLM local, procesa el índice compacto en lotes de <= 50 títulos (respetando el techo de 4.096 tokens) para proponer títulos de capítulos cálidos y un orden gastronómico coherente, además de normalizar abreviaturas receta por receta sin tocar las notas familiares (`author_note`).
2. **Preimpresión y Compilación Typst en el Dispositivo:**
   * Verifica resolución efectiva de cada foto ($\text{DPI} \ge 220$ a tamaño real en milímetros) y adapta automáticamente la plantilla si una foto antigua tiene baja resolución.
   * Compila localmente `interior.pdf` (con sangrado de `3mm`, margen interior *gutter* adaptado a tapa dura o espiral, control de viudas/huérfanas e índice alfabético automático por ingrediente).
   * Calcula el grosor exacto del lomo según el número final de páginas y el gramaje (`paper_ppi`) y compila `cover.pdf`.
   * Los dos PDF salen etiquetados para lectores de pantalla (PDF/UA-1): título, encabezados, listas de ingredientes y pasos, y el nombre de la receta como texto alternativo de cada foto. Si PDF/UA-1 rechaza algo que ha escrito la persona, como un emoji sin dibujo en las fuentes, se exporta el PDF etiquetado sin esa norma. Texto de cocinar a 10 pt o más; el resto, a 9 pt o más.
3. **Impresión y Encuadernación:**
   * **Modo Directo Gratuito:** Exporta los PDFs de imprenta listos para llevar a una encuadernadora local o imprimir en casa.
   * **Modo 1-Clic (Opcional):** Sube los dos PDFs generados a través del `relay-server` hacia una API Print-on-Demand (ej. Lulu Print API o Gelato API) previo pago en Stripe Checkout.

### 6.6. Dictado de Recetas por Voz (`tauri-plugin-local-speech` + `crates/heuristic-nlp`)
**Objetivo:** que las personas que no se manejan escribiendo, sobre todo mayores, puedan guardar sus recetas contándolas en voz alta. El sistema operativo transcribe y el motor en Rust ordena.

1. **Captura guiada (por defecto):** la app hace tres preguntas, una por pantalla: *"¿Cómo se llama el plato?"*, *"¿Qué lleva y para cuántos es?"* y *"¿Cómo se hace?"*. Cada respuesta ya indica a qué sección pertenece, lo que evita tener que adivinarlo, y acorta cada grabación. Hay también un **modo libre** para contar la receta de corrido.
2. **Transcripción solo en el dispositivo:**

   | Plataforma | Motor | Condición |
   |---|---|---|
   | iOS 26+ | `SpeechAnalyzer` (`SpeechTranscriber` / `DictationTranscriber`) | Español disponible y modelo instalado |
   | iOS anterior | `SFSpeechRecognizer` con `requiresOnDeviceRecognition = true` | `supportsOnDeviceRecognition == true` |
   | Android 12+ (API 31) | ML Kit GenAI Speech Recognition (beta; admite `es-ES`) | Disponible en el dispositivo |
   | Android 12+ (API 31) | `createOnDeviceSpeechRecognizer` (marcado como obsoleto) | `isOnDeviceRecognitionAvailable == true` |
   | Resto y Web | Sin dictado: escribir o escanear | — |

   * Queda prohibido el reconocedor por defecto de cada sistema sin garantía local, porque puede enviar el audio a servidores. `EXTRA_PREFER_OFFLINE` no es garantía suficiente.
   * El modelo de idioma puede requerir una descarga inicial del sistema operativo. La app avisa antes; después funciona sin conexión.
   * El audio no se guarda en disco ni sale del teléfono. Solo se conserva el texto.
3. **Normalización determinista (`heuristic-nlp::dictation`):** convierte texto corrido en líneas con cabeceras que entiende el parser existente. Resuelve números hablados, ingredientes encadenados, marcadores de paso, muletillas y rectificaciones (*"dos huevos, no, tres"*).
4. **Estructuración:** el normalizador reparte lo dicho en los mismos campos que rellena quien escribe la receta (`WrittenRecipe`) y el parser de siempre analiza cada línea. No hay límite de longitud. El LLM del sistema no interviene en el dictado.
5. **Sin datos inventados:** el texto solo se corta y se ordena, no se completa. Lo que no se dijo (nombre, personas, ingredientes, pasos) sale como pregunta en la revisión (`review_marks`). Las cantidades que faltan se proponen aparte (§6.7) y solo entran en la receta si la persona las acepta.
6. **Revisión obligatoria:** la receta no se guarda sin confirmación. La transcripción original se puede consultar durante la revisión.
7. **También al corregir:** cada casilla de «Escribirla» y de «Corregir la receta» se puede dictar. Lo dictado ahí no se guarda como borrador.
8. **Sin pérdida de trabajo:** cada segmento final se guarda como borrador. Una llamada, un silencio largo o el cierre de la app no obligan a repetir lo dictado.

```rust
pub enum DictationSection { Title, Ingredients, Steps, Free, Note }

pub struct DictationSegment {
    pub section: DictationSection,
    pub text: String,
    pub confidence: Option<f32>, // No todos los motores la devuelven
}

pub struct DictationTranscript {
    pub locale: String,          // "es-ES"
    pub segments: Vec<DictationSegment>,
}
```

### 6.7. Ayuda para Completar la Receta (`heuristic-nlp::review`)

Repasa una receta escrita, dictada, pegada, importada o fotografiada antes de guardarla, y también al corregir una ya guardada. Es determinista, funciona sin conexión en el móvil y en la web, y no usa ningún LLM.

1. **Orden del texto (`tidy`):** mayúsculas, puntos finales, espacios y líneas vacías. No cambia palabras ni cantidades. En una receta nueva se aplica solo, una vez; en una guardada hay que pulsar un botón.
2. **Cantidades que faltan (`suggestions`, sitio `ingredients`):** salen de una tabla de cantidades habituales por persona, según el alimento y el tipo de plato, multiplicadas por el número de comensales. También se proponen los ingredientes que aparecen en los pasos y no en la lista.
3. **Datos que faltan en los pasos (`suggestions`, sitio `steps`):** tiempo de cocción y temperatura del horno habituales.
4. **Avisos (`advice`):** cantidad muy alta o muy baja para los comensales, temperatura imposible, tiempo demasiado corto o largo, pasos en un orden que no cuadra, pasos sin ninguna acción e ingredientes que no se usan. Un aviso no cambia la receta ni impide guardarla.
   * Si ningún paso dice cuánto dura, el tiempo total es desconocido (`RecipeDocV1::total_minutes() == 0`): no se muestra ni en pantalla ni en el libro, y la receta no sale al buscar platos rápidos.
5. **Decide la persona:** ninguna sugerencia se aplica sin pulsar «Poner» o «Ponerlo todo», y se puede deshacer. Un alimento que no está en la tabla se deja sin sugerencia.

Contrato: `review_recipe(fields, catalog) -> RecipeReview { tidy, untidy, suggestions, advice }` y `apply_suggestions(fields, chosen)`. Se expone como `cmd_review_recipe` y `cmd_apply_suggestions` (Tauri) y `wasm_review_recipe` y `wasm_apply_suggestions` (web). Suite: `recipe_review_suite`.

---

## 7. Especificación del Backend Mínimo Ciego (`crates/relay-server`)

Sin endpoints de IA, sin claves de OpenAI/Google/Anthropic, sin cuentas de usuario ni lectura de recetas en texto plano:

| Método y Ruta | Función | Datos que ve el Servidor |
|---|---|---|
| `POST /v1/share` | Guarda un blob cifrado `XChaCha20-Poly1305` (máx. 5 MB, con límite de subidas por IP) en el disco local del servidor | Bytes cifrados opacos + tamaño + TTL + huella del secreto de borrado + título público si el emisor lo envía |
| `GET /v1/share/{id}` | Devuelve el blob cifrado opaco (servible tras caché del proxy) | Bytes cifrados opacos |
| `DELETE /v1/share/{id}` | Borra el blob si `BLAKE3(X-Delete-Secret)` coincide con la huella guardada | Secreto de borrado |
| `GET /s/{id}` | Sirve la web con etiquetas OpenGraph: título genérico, o el título público si el emisor lo envió | Identificador |
| `POST /v1/mailbox` | Registra un `box_id` colaborativo y su clave pública post-cuántica `X-Wing` (`1.216` bytes). Como mucho 10.000 buzones; después, `507 mailbox_limit_reached`. Un buzón sin sobres se borra tras `SHARE_TTL_DAYS` días sin registros ni envíos. Exige la huella `BLAKE3` del secreto del organizador (`400` si falta) | `box_id` + clave pública `X-Wing` + huella del secreto |
| `GET /v1/mailbox/{box_id}/pubkey` | Entrega la clave pública `X-Wing` (que el cliente valida contra `#blake3_256(pubkey)`) | Clave pública `X-Wing` (`1.216` bytes) |
| `/v1/spaces` y `/v1/spaces/{id}/…` | Buzones compartidos: registro de miembros, peticiones de entrada y recetas. Rutas en `BUZONES_SPEC.md` §5 | Claves públicas, apuntes y cabeceras firmados, huellas de los tokens, nombres y recetas cifrados |
| `POST /v1/mailbox/{box_id}/items` | Deposita un sobre cifrado `X-Wing` + `XChaCha20-Poly1305` en el buzón del libro familiar (como mucho 200 sobres y 100 MiB por buzón; después, `507 mailbox_full`) | Sobre cifrado opaco + tamaño |
| `GET /v1/mailbox/{box_id}/items` | Lista, por páginas, los metadatos de los sobres pendientes del buzón (`limit`, `after`); no devuelve su contenido. Exige `X-Delete-Secret` (`403` si falta o no coincide) | Secreto del buzón; identificador, tamaño y fechas de cada sobre |
| `GET /v1/mailbox/{box_id}/items/{item_id}` | Descarga un sobre cifrado para que el dueño lo descifre en local. Exige `X-Delete-Secret` (`403` si falta o no coincide) | Secreto del buzón y sobre cifrado opaco |
| `POST /v1/qr/session`, `GET /v1/qr/session/{id}/pubkey`, `POST /v1/qr/session/{id}/approve` y `GET /v1/qr/session/{id}/stream` | Conecta un navegador con el móvil mediante el código QR (§10). La sesión vive en memoria 120 segundos | Clave pública `X-Wing` efímera y aprobación cifrada |
| `POST /v1/qr/code` | Abre una sesión de código escrito de 600 segundos. Devuelve `201` con `session_id`, `code_id` y `ttl_seconds` | Clave pública `X-Wing` efímera |
| `PUT /v1/qr/session/{session_id}/approval-token` | Registra una sola vez el hash del token de aprobación (`204`; después, `409`) | Hash del token |
| `GET /v1/qr/code/{code_id}/pubkey` | Entrega la clave pública del navegador al móvil que ha escrito el código (`404` si no existe o el navegador aún no ha registrado el token, `410` si ha caducado) | Primeros 4 caracteres del código |
| `POST /v1/qr/code/{code_id}/approve` | Aprueba la conexión y crea el canal (`403` con un token incorrecto, `409` si ya está aprobada) | Token, aprobación cifrada y hash del token del canal |
| `POST /v1/print/quote` | Consulta coste de impresión + envío a través del trait `PrintProvider` (Lulu/Gelato) según páginas, formato y destino | Metadatos físicos del libro (páginas, tamaño, país) |
| `POST /v1/print/checkout` | Inicia checkout y entrega el pedido al `PrintProvider` desacoplado. Sin imprenta configurada (`PRINT_CHECKOUT_BASE_URL`) responde `503 print_checkout_unavailable` | Metadatos de fabricación y URLs temporales |
| `PUT` / `GET /v1/print/files/{order_id}/{interior\|cover}.pdf` | Guarda 72 horas y sirve los PDF de un pedido de imprenta, verificando su SHA-256 | PDF del libro |
| `DELETE /v1/mailbox/{box_id}/items/{item_id}` | Borra un sobre ya recogido si el organizador presenta el secreto del buzón | Secreto del buzón |

---

## 8. Diseño de Interfaz (UI Minimalista, Funcional y Familiar)

* **Estética:** Papel cálido `#FAF8F5`, tinta `#1C1917`, jerarquía tipográfica editorial clara, botones amplios pensados para todas las edades de la familia. Indicador discreto de privacidad ("100 % en tu dispositivo").
* **4 Vistas Principales:**
  1. **Recetario:** Buscador único en lenguaje natural + filtros rápidos en un toque (*< 20 min*, *Cuchara*, *Postres de casa*).
  2. **Capturar (`+`):** *Escanear foto/manuscrito*, *Dictar receta*, *Pegar enlace web*, *Escribir receta*.
  3. **Ficha y Modo Cocina ("Manos Sucias"):** Escalado inteligente de raciones, desglose nutricional claro con cobertura de ingredientes, botón *"Sugerir variante"* y modo pantalla encendida con pasos grandes y temporizadores integrados.
  4. **Estudio del Libro y Copias:** Asistente de maquetación con vista previa real generada por Typst, descarga de PDFs de imprenta y configuración de backup automático (iCloud / Drive / WebDAV / ZIP).

---

## 9. Plan de Implementación por Fases para el Agente (Orden Estricto)

> **Regla de ejecución para el agente:** Prohibido usar `.unwrap()` o `.expect()` fuera de tests; usar `thiserror` en librerías. No avanzar a la fase `N+1` hasta que `cargo test --workspace` y `cargo clippy --workspace -- -D warnings` estén limpios en la fase `N`.

* **Fase 1 — Dominio, Catálogo Nutricional y Parser Heurístico (`domain`, `db`, `nutrition`, `heuristic-nlp`):**
  * Esquema SQLite completo, semilla inicial de `food_catalog` (con densidades g/ml y pesos por unidad) y `culinary_substitutions`, cálculo nutricional determinista, escalado no lineal y parser en Rust capaz de estructurar texto OCR de recetas sin ningún LLM.
  * *Verificación:* Suite de tests con 20 textos reales de recetas caseras en español (con medidas como *"1 vaso"*, *"2 cdas"*, *"pizca"*) validando estructuración, gramos y cálculo exacto de calorías/alérgenos.
* **Fase 2 — Búsqueda Híbrida Local e Importador Web (`local-embed`, `importer`):**
  * Implementar `crates/local-embed` generando vectores normalizados `FLOAT[256]` (la app conecta `DeterministicEmbedder` basado en hash + grupos conceptuales culinarios; `CandleBertEmbedder` con `candle` queda implementado en el crate sin conectarse al arranque de la app), conectar `recipes_vec` (`BLOB` `f32[256]` con funciones escalares propias en recorrido completo) + `FTS5` con fusión RRF, e implementar el extractor `schema.org/Recipe` desde HTML.
  * *Verificación:* Tests de búsqueda híbrida por grupos conceptuales offline (*"algo caliente para un día de lluvia"* encontrando guisos/sopas sin coincidencia exacta de palabras mediante `DeterministicEmbedder`) ejecutándose en menos de 50 ms por consulta.
* **Fase 3 — Plugins Móviles de IA Nativa y Seguridad (`tauri-plugin-local-ocr`, `tauri-plugin-local-ai`, `tauri-plugin-mobile-security`):**
  * Implementar OCR nativo (`VisionKit` / `ML Kit Text`), puente hacia `FoundationModels` (`@Generable` en Swift) y stub Android para `ML Kit GenAI` (Gemini Nano en Kotlin, devolviendo `available: false` / `not_implemented` mientras no se integre el SDK) con fallback automático a `heuristic-nlp` si el dispositivo no es compatible o excede cuota de batería, más identificación biométrica (las órdenes de Keychain/Keystore del plugin están escritas, sin conectar a la app).
  * *Verificación:* Tests de contrato del trait `OnDeviceAssistant` simulando los tres estados (`Available`, `BatteryQuotaExceeded`, `Unavailable`).
* **Fase 4 — Cifrado E2EE Híbrido Post-Cuántico, Backups, WebAssembly y Relay Ciego (`crypto`, `sync-backup`, `wasm-web`, `relay-server`):**
  * Cifrado `XChaCha20-Poly1305` + `BLAKE3` con clave en `#fragment`, buzón colaborativo post-cuántico `X-Wing` (`X25519` + `ML-KEM-768`) con verificación anti-MITM `#pk_hash`, firmas duales `Ed25519` + `ML-DSA-65`, snapshots `.tar.zst` cifrados con `Argon2id` + cliente WebDAV (el cliente S3 de esta fase se retiró en la Fase 7), compilación limpia `wasm32-unknown-unknown` para la PWA y micro-servidor ciego `Axum`.
  * *Verificación:* Tests end-to-end de opacidad `#key`, buzón `X-Wing` (incluyendo detección de ataque MITM sobre la clave pública), firmas híbridas PQ/T, backup `.tar.zst` cifrado y compilación de `wasm-web` para `wasm32-unknown-unknown`.
* **Fase 5 — Interfaz Svelte 5 + Tauri v2 y Motor Editorial Typst (`ui-shared`, `tauri-app`, `web-pwa`, `book-engine`):**
  * Construir las 4 vistas minimalistas, Modo Cocina con *WakeLock* y temporizadores, motor Typst embebido con auditoría de DPI, cálculo dinámico de lomo (`interior.pdf` + `cover.pdf`) y conector opcional Print-on-Demand.
  * *Verificación:* Generación local en menos de 2 segundos de un libro de prueba de 15–20 recetas verificando dimensiones exactas de sangrado y lomo en los PDFs resultantes.
* **Fase 6 — Plataforma Web `cocinametu.es` (Web Pública + Área Privada con Emparejamiento QR Post-Cuántico):**
  * Sitio público en español (`/`, `/s/{id}#key`, `/m/{box_id}#pk_hash`), recetario en el navegador (`/app`), autenticación QR efímera híbrida `X-Wing` + firma dual `Ed25519 + ML-DSA-65`, sincronización diferencial cifrada E2EE (`/v1/sync/{channel_id}`), revocación de dispositivos desde el móvil y despliegue unificado en `relay-server` + Docker con cabeceras `CSP`, `COOP/COEP` y `HSTS`.
* **Fase 7 — Compartición Avanzada Autoalojada y Offline (`relay-server`, `domain`, `crypto`, `db`, `sync-backup`, `wasm-web`, `ui-shared`, `tauri-app`, `web-pwa`):**
  * Almacén en disco del propio servidor con cuota, caducidad y purga periódica; enlaces anulables con vista previa opcional; paquete `ShareBundleV1` de 1 a N recetas; archivo `.cocina` con contraseña opcional; código QR directo; importación con detección de duplicados y variantes; componentes `ShareSheetBento` e `ImportBundleModal`. Especificada en [`SHARING_SPEC.md`](./SHARING_SPEC.md), que recoge también las desviaciones y lo pendiente.
  * *Verificación:* suites `phase7_self_hosted_sharing_suite` (servidor) y `phase7_sharing_live_http_suite` (dos dispositivos contra el servidor en un puerto local, y canales sin servidor), además de tests de `domain`, `db`, `crypto`, `sync-backup` y `wasm-web`.
* **Fase 8 — Dictado de Recetas por Voz (`tauri-plugin-local-speech`, `heuristic-nlp`, `domain`, `db`, `ui-shared`):**
  * Transcripción en el dispositivo, normalizador de texto dictado, captura guiada de tres preguntas, borrador recuperable y revisión antes de guardar (§6.6). Ayuda para completar la receta con cantidades, tiempos y avisos (§6.7).
  * *Verificación:* Suite de al menos 15 transcripciones realistas en español, tests de contrato del plugin simulado y prueba en modo avión en iPhone y Android reales.
* **Fase 9 — Buzones Compartidos (`crypto`, `relay-server`, `db`, `tauri-app`, `ui-shared`, `web-pwa`):**
  * Lugar común de recetas para varias personas: invitación por enlace que abre la app, aceptación por una persona encargada, recetas con autor, marca en la lista, avisos dentro de la app y uso sin conexión. Registro de miembros firmado y claves por época. Sustituye al buzón de la Fase 7. Especificada en [`BUZONES_SPEC.md`](./BUZONES_SPEC.md).
  * *Verificación:* suites `spaces_suite` (servidor) y `phase9_spaces_live_http_suite` (varios móviles contra el servidor en un puerto local), y prueba entre un iPhone y un Android reales.

---

## 10. Arquitectura Web `cocinametu.es` y Emparejamiento Post-Cuántico (QR o código escrito)

El ordenador se conecta con el móvil de dos formas: con la foto al código QR (puntos 1 y 2) o escribiendo en el móvil un código de 16 caracteres, para quien no puede usar la cámara (punto 2 bis). La sincronización y la revocación son las mismas en las dos.

1. **Sin cuentas en servidor ni contraseñas en la nube (Zero-Knowledge Pairing):**
   * El navegador (`wasm-web`) genera en RAM un par efímero **`X-Wing` (`X25519 + ML-KEM-768`, `pk_web` de `1.216` B)**, registra `{ session_id, pk_web }` en `POST /v1/qr/session` (en memoria del relay con `TTL = 120 s` y rate-limiting por IP; un `session_id` que ya tiene una sesión activa recibe `409 qr_session_already_exists`) y se suscribe a `GET /v1/qr/session/{id}/stream` (SSE / streaming de estado).
   * Para máxima velocidad de escaneo y baja densidad visual, el código QR codifica exclusivamente:
     `cocinametu://pair?s={session_id}&h={base64url(blake3_256(pk_web))}&c={base64url(secreto)}`
   * `c` es un secreto aleatorio de 128 bits que el navegador genera para cada sesión. Solo se muestra en pantalla, dentro del QR: el navegador no lo envía en ninguna petición y el relay no lo recibe. Un QR sin `c` (formato anterior) se rechaza.
2. **Aprobación Biométrica y Firma Híbrida desde el Móvil (`tauri-app`):**
   * El teléfono escanea el QR y pide cara, huella o código del móvil (`confirm_biometric` de `tauri-plugin-mobile-security`). En la aplicación de escritorio, donde no hay biometría, pregunta en pantalla antes de conectar. La confirmación vale para ese código QR y para un solo intento; sin ella no se hace ninguna petición (con el código escrito es distinto, punto 2 bis). Después descarga `GET /v1/qr/session/{id}/pubkey` y **verifica obligatoriamente `BLAKE3(pk_web) == h`** antes de encapsular (abortando cualquier intento de sustitución MITM del servidor).
   * El móvil genera un `channel_id` y una clave simétrica de canal `K_sync` (256 bits) + token de revocación, firma la vinculación `(session_id || h || channel_id)` con su par híbrido **`Ed25519 + ML-DSA-65` (FIPS 204)**, cifra la aprobación con `XChaCha20-Poly1305` usando una clave derivada del secreto `c` (`BLAKE3 derive_key`, con `session_id` y `h` como datos autenticados), encapsula el resultado con `X-Wing` hacia `pk_web` y deposita tanto la aprobación (`POST /v1/qr/session/{id}/approve`) como el snapshot/delta inicial cifrado con `XChaCha20-Poly1305` en `POST /v1/sync/{channel_id}`.
   * **Qué autentica la aprobación.** El navegador solo acepta una aprobación que se descifra con la clave derivada de `c`, es decir, creada por quien ha leído el QR. El relay conoce `session_id` y `pk_web`, pero no `c`, así que no puede fabricar una aprobación válida; sí puede impedir la vinculación (no entregando la aprobación o entregando una inválida). La firma híbrida del móvil no autentica la aprobación: la clave pública con la que se verifica viaja dentro de la propia aprobación y el navegador no la conoce de antemano. El navegador comprueba que la firma es correcta, pero no guarda esa clave ni la usa después.
   * Si el navegador pierde la conexión del `stream` y vuelve a abrirla, el relay le entrega la aprobación que llegó mientras tanto. Vale también para el código escrito.

   **2 bis. Código escrito (`crates/crypto/src/typed_code.rs`, `crates/relay-server/src/qr_sync.rs`):**
   * **Formato.** 16 caracteres del alfabeto base32 de Crockford en 4 grupos de 4. Los 4 primeros son el `code_id`, que asigna el relay al azar y no se repite entre las sesiones abiertas. Los otros 12 son un secreto de 60 bits que genera Wasm en el navegador y que no se envía en ninguna petición. Al leerlo no importan las mayúsculas, los espacios ni los guiones; `O` vale como `0`, e `I` y `L` como `1`. Cualquier otro carácter se rechaza.
   * **Secreto de emparejamiento.** 16 bytes de `Argon2id` v1.3 (`m = 65536 KiB`, `t = 4`, `p = 1`). La contraseña son los 12 caracteres ya normalizados; la sal es `"cocinametu typed code pairing v1 argon2id salt|" + code_id + "|" + BLAKE3(pk_web)`, así que depende de la clave pública del navegador.
   * **Aprobación.** Es la del QR con etiquetas propias en la cabecera, la clave, los datos autenticados y la firma (`CMTTCP01` en vez de `CMTQRP02`), para que una aprobación de una vía no sirva en la otra.
   * **Token de aprobación.** Los dos extremos derivan del secreto, con `BLAKE3 derive_key` y un contexto propio, un token que el móvil presenta en el cuerpo de la aprobación. El navegador registra su hash antes de enseñar el código; hasta entonces el relay responde `404` a ese código. Un token incorrecto recibe `403` y no gasta la sesión.
   * **Confirmación en el móvil.** El móvil descarga la clave pública para resolver el código y después pide la misma confirmación que con el QR; sin ella no envía la aprobación. La confirmación queda unida a ese código y vale para un intento. El secreto no pasa a TypeScript: la interfaz recibe una referencia opaca. La aprobación se envía solo al servidor que entregó la clave pública.
   * **Límites.** 600 segundos y un solo uso (el QR sigue en 120 segundos). Como mucho 20 sesiones abiertas por dirección (`/64` en IPv6), después `429`; y 10.000 en total, después `507`.
   * **Qué protege y qué no.** Un relay que cambiara la clave pública tendría que adivinar el secreto de 60 bits, con un `Argon2id` por intento: es menos margen que los 128 bits del QR. El hash del token permite probar secretos sin conexión con ese mismo coste, pero acertar no abre la aprobación, que va encapsulada hacia la clave del navegador. Ningún cifrado evita que alguien convenza a otra persona de escribir un código ajeno: por eso la pantalla avisa de no escribir un código recibido y la confirmación es obligatoria. Como en el QR, el relay sirve también el código de la web, y hay que confiar en él para eso.
3. **Sincronización Diferencial Opaca y Revocación:**
   * Los deltas cifrados viajan por `/v1/sync/{channel_id}` (`POST` / `GET`) como blobs opacos efímeros autenticados con `XChaCha20-Poly1305`.
   * **Token de canal.** Las dos peticiones exigen la cabecera `X-Sync-Token`. El token sale de `K_sync` y de `channel_id` con `BLAKE3 derive_key` y un contexto propio (`crates/crypto`, `SyncChannelKey::channel_token_b64`), de modo que lo calculan los dos extremos y nadie más; el servidor no puede obtener de él la clave de cifrado. El móvil registra `sync_token_hash_b64 = base64url(BLAKE3(token))` en `POST /v1/qr/session/{id}/approve` (campo obligatorio) y el servidor compara en tiempo constante. Sin cabecera responde `403 missing_sync_token`; con otro valor, `403 invalid_sync_token`, también si el canal está revocado. Conocer el `channel_id` no basta para leer la cola ni para escribir en ella. El navegador obtiene el token de Wasm (`wasm_active_sync_channel_token`); `K_sync` no pasa a TypeScript.
   * Cada delta lleva el emisor (`sender`: `mobile` o `web`) y un contador por emisor y canal (`sequence`) que crece a partir de 1; el snapshot inicial del móvil usa el 1. Los datos autenticados son `cocinametu-sync-v2:{channel_id}:{sender}`. No se aceptan deltas del formato anterior.
   * El receptor (`accept_sync_delta`, `crates/crypto`) rechaza los deltas que ha creado él mismo y los que no tienen un contador mayor que el último aceptado. Si el contador salta más de uno, acepta el delta e informa de cuántos faltan (`skipped` en la web, `skipped_deltas` en la aplicación). El `seq` que asigna el servidor solo sirve para el parámetro `after_seq`.
   * La aplicación guarda los contadores en SQLite (`sync_delta_counters`). El navegador los tiene solo en memoria, mientras dura la sesión vinculada.
   * Desde los ajustes del móvil el usuario puede listar sus navegadores vinculados y revocar cualquiera al instante (`DELETE /v1/sync/{channel_id}` autenticado con `BLAKE3(revoke_secret)`).
   * La app marca un navegador como revocado solo cuando el relay responde `2xx` o `404` a ese `DELETE`. Sin red o con cualquier otra respuesta, la anulación queda **pendiente**: se guarda, la lista la distingue (`revocation_pending`), la app deja de publicar y descargar en ese canal y vuelve a pedirla al abrirse y en la siguiente vinculación, anulación o sincronización. Si la dirección guardada no es un origen admitido, no se envía el secreto y el navegador se anula solo en el dispositivo.
   * Al vincular, el navegador se añade a la lista solo cuando `/approve` responde `2xx`.
   * La lista de navegadores vinculados se guarda en la base SQLite de la app (tabla `linked_browsers`): canal, etiqueta, dirección del relay, fecha, estado (incluida la anulación pendiente), secreto de revocación, clave del canal y últimas secuencias publicada y descargada. Al abrir la app se carga, así que un navegador se puede listar y revocar después de cerrarla. El secreto de revocación y la clave del canal se guardan igual que los secretos de borrado de los enlaces compartidos: sin cifrar dentro de la base de la app.
   * El par de firma híbrida del móvil se genera en cada arranque y no se guarda: el navegador verifica la firma con la clave que llega dentro de la propia aprobación y no la compara con ninguna anterior.
4. **Rutas Web (`apps/web-pwa` servidas por `crates/relay-server`):**
   * `/` — Portada con un único objetivo, instalar la aplicación; la información técnica está aparte, en `/tecnico` (`UI_SPEC.md` §6).
   * `/privacidad` y `/aviso-legal` — Titular del servicio, datos que trata y plazos. Enlazadas al pie de todas las páginas públicas.
   * `/s/{id}#key` — Visor público E2EE con escalado no lineal, 3 anillos nutricionales, Modo Cocina con `WakeLock` y exportación.
   * `/m/{box_id}#pk_hash` — Buzón colaborativo público con cifrado post-cuántico `X-Wing` en navegador para enviar recetas escritas al libro familiar, sin instalar nada. No admite fotos. El nombre de quien envía, si lo escribe, va en la nota de la receta.
   * `/app` — Workspace privado Desktop Bento de 3 columnas con dos modos explícitos de persistencia en el navegador:
     * **`remember_encrypted` («Guardar mis recetas aquí»):** modo por defecto cuando el navegador dispone de almacenamiento persistente; guarda las recetas y los enlaces enviados (con su secreto de borrado) en OPFS (con respaldo en IndexedDB). El archivo va envuelto con una clave que se guarda en `localStorage`, en el mismo navegador, así que **no protege las recetas** frente a quien pueda leer el perfil del navegador: la interfaz no lo llama cifrado y avisa de no usarlo en un ordenador compartido. La vinculación con el móvil (`channel_id`, `K_sync` y hash de revocación) no se guarda: tras recargar, la web conserva las recetas pero hay que vincularla otra vez, y una revocación hecha desde el móvil después de recargar ya no borra las recetas guardadas en ese navegador.
     * **`ephemeral_ram` («Borrarlas de aquí» / sesión efímera en RAM):** mantiene las recetas únicamente en memoria RAM (limpiada con `zeroize` al cerrar `pagehide`), borra cualquier bóveda previa al activarse, muestra un aviso visible en la barra de estado de la PWA con acceso rápido a exportar `.cocina` o activar `remember_encrypted`, y registra confirmación de salida (`beforeunload`) solo cuando hay recetas en memoria en este modo.
   * `POST /v1/web/logout` — Cierre de sesión de la web: responde `204` con `Clear-Site-Data: "cookies", "storage", "cache"`. Solo a peticiones que salen de la propia web (`Sec-Fetch-Site: same-origin` o, si el navegador no la envía, un `Origin` cuyo host coincide con `Host`); cualquier otra recibe `403` sin esa cabecera, para que otro sitio no pueda borrar los datos guardados en el navegador de quien lo visita.
