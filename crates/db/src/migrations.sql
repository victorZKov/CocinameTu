-- Migración V1: Esquema completo de SPEC.md §4 (Local-First SQLite)

-- 1. Tabla principal de recetas
CREATE TABLE IF NOT EXISTS recipes (
    id TEXT PRIMARY KEY,                      -- UUIDv7
    slug TEXT NOT NULL,
    title TEXT NOT NULL,
    author_note TEXT,                         -- Historia o truco familiar ("El toque de la abuela")
    source_type TEXT NOT NULL,                -- 'ocr_photo', 'url', 'manual', 'shared'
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

CREATE INDEX IF NOT EXISTS idx_recipes_category ON recipes(dish_category) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_recipes_updated_at ON recipes(updated_at DESC) WHERE deleted_at IS NULL;

-- 2. Ingredientes normalizados
CREATE TABLE IF NOT EXISTS recipe_ingredients (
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

CREATE INDEX IF NOT EXISTS idx_recipe_ingredients_recipe ON recipe_ingredients(recipe_id, sort_order);

-- 3. Pasos de preparación
CREATE TABLE IF NOT EXISTS recipe_steps (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    step_number INTEGER NOT NULL,
    instruction TEXT NOT NULL,
    timer_seconds INTEGER,
    temperature_celsius INTEGER
);

CREATE INDEX IF NOT EXISTS idx_recipe_steps_recipe ON recipe_steps(recipe_id, step_number);

-- 4. Multimedia local
CREATE TABLE IF NOT EXISTS recipe_media (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    local_rel_path TEXT NOT NULL,
    width_px INTEGER NOT NULL,
    height_px INTEGER NOT NULL,
    sha256_hash TEXT NOT NULL,
    is_cover INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_recipe_media_recipe ON recipe_media(recipe_id);

-- 5. Catálogo nutricional + densidades culinarias (por 100g de porción comestible)
CREATE TABLE IF NOT EXISTS food_catalog (
    food_id TEXT PRIMARY KEY,
    name_es TEXT NOT NULL,
    aliases_es TEXT NOT NULL,                 -- Sinónimos ("AOVE,aceite de oliva,aceite virgen")
    density_g_per_ml REAL DEFAULT 1.0,        -- Ej: aceite=0.91, harina=0.55, miel=1.42
    avg_unit_weight_g REAL,                   -- Peso medio por unidad si aplica
    culinary_role TEXT NOT NULL,              -- 'fat', 'sweetener', 'flour', 'protein', 'vegetable', 'spice', 'dairy', 'liquid'
    flavor_contribution_json TEXT NOT NULL,   -- Aporte base al perfil de sabor
    kcal_100g REAL NOT NULL,
    protein_g REAL NOT NULL,
    carbs_g REAL NOT NULL,
    sugars_g REAL NOT NULL,
    fat_g REAL NOT NULL,
    saturated_fat_g REAL NOT NULL,
    fiber_g REAL NOT NULL,
    sodium_mg REAL NOT NULL,
    allergens_json TEXT NOT NULL,             -- ["gluten", "milk", "egg", "nuts", ...]
    source TEXT NOT NULL DEFAULT '',          -- Ej: 'USDA_FDC'
    source_ref TEXT NOT NULL DEFAULT ''       -- Ej: 'NDB:04053' o 'FDC:2257044'
);

CREATE INDEX IF NOT EXISTS idx_food_catalog_role ON food_catalog(culinary_role);

-- 6. Tabla de sustituciones culinarias verificadas
CREATE TABLE IF NOT EXISTS culinary_substitutions (
    id TEXT PRIMARY KEY,
    target_goal TEXT NOT NULL,                -- 'lower_fat', 'gluten_free', 'vegan', 'boost_umami', 'reduce_sugar'
    from_food_id TEXT,                        -- Ingrediente o rol origen
    from_culinary_role TEXT,
    replacement_text_es TEXT NOT NULL,
    gram_ratio REAL NOT NULL DEFAULT 1.0,
    technique_note_es TEXT
);

CREATE INDEX IF NOT EXISTS idx_culinary_substitutions_goal ON culinary_substitutions(target_goal);

-- 7. Índice léxico FTS5 sin acentos
CREATE VIRTUAL TABLE IF NOT EXISTS recipes_fts USING fts5(
    recipe_id UNINDEXED,
    title,
    ingredients_text,
    author_note,
    tags_text,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- 8. Índice vectorial universal sqlite-vec (reservado para Fase 2 según SPEC.md §4 y §9)
-- CREATE VIRTUAL TABLE recipes_vec USING vec0(recipe_id TEXT PRIMARY KEY, embedding FLOAT[256]);

-- 9. Proyectos de Libros de Recetas
CREATE TABLE IF NOT EXISTS book_projects (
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
