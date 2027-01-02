#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod dictation;
pub mod hybrid_search;
pub mod sharing;
pub mod spaces;

use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

pub use dictation::DictationDraft;
pub use hybrid_search::{
    blob_cosine_similarity, decode_f32_vec_le, encode_f32_vec_le, extract_explicit_filters,
    recipe_matches_filters, recipes_fts_bm25_sql, ExtractedQuery, HybridSearchHit, SearchFilters,
    VectorSearchHit, DEFAULT_MIN_VECTOR_COSINE_SIMILARITY, DEFAULT_RRF_K,
    RECIPES_FTS_BM25_WEIGHT_AUTHOR_NOTE, RECIPES_FTS_BM25_WEIGHT_INGREDIENTS,
    RECIPES_FTS_BM25_WEIGHT_RECIPE_ID, RECIPES_FTS_BM25_WEIGHT_TAGS, RECIPES_FTS_BM25_WEIGHT_TITLE,
    VECTOR_BLOB_BYTES, VECTOR_DIMS,
};
use recetario_domain::{
    fit_phase_minutes_to_total, new_uuid_v7, normalize_search_text, CulinaryRole,
    CulinarySubstitution, Difficulty, DishCategory, DomainError, ExtractionEngine, FlavorProfile,
    FlavorWeights, FoodCatalogEntry, IngredientItem, RecipeDocV1, ScalingMode, SourceType,
    StepItem, SubstitutionGoal, MAX_TOTAL_MINUTES, RECIPE_SCHEMA_VERSION_V1,
};
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
pub use sharing::{
    CollaborativeMailboxRow, ConflictMatch, ImportConflict, ImportOutcome, ImportResolution,
    LinkedBrowserRow, PendingSyncOp, PendingSyncOutboxRow, RecipeHistoryEntry, ShareLinkRecord,
    SyncConflictChange, SyncConflictRow,
};
pub use spaces::{
    NewSpaceNotice, RecipeSpaceMark, RecipeSpaces, SpaceContent, SpaceCounts, SpaceLogUpdate,
    SpaceNotice, SpaceNoticeKind, SpacePendingOp, SpaceRecipeRow, SpaceRow, SpaceStatus,
    SPACE_COLORS, SPACE_NOTICE_TTL_SECS,
};
use thiserror::Error;

const MIGRATION_V1_SQL: &str = include_str!("migrations.sql");
const MIGRATION_V2_SQL: &str = include_str!("migrations_v2.sql");
const MIGRATION_V3_SQL: &str = include_str!("migrations_v3.sql");
const MIGRATION_V4_SQL: &str = include_str!("migrations_v4.sql");
const MIGRATION_V5_SQL: &str = include_str!("migrations_v5.sql");
const MIGRATION_V6_SQL: &str = include_str!("migrations_v6.sql");
const MIGRATION_V7_SQL: &str = include_str!("migrations_v7.sql");
/// Migraciones en orden; cada una se aplica una sola vez dentro de su propia transacción.
const MIGRATIONS: &[(i32, &str)] = &[
    (1, MIGRATION_V1_SQL),
    (2, MIGRATION_V2_SQL),
    (3, MIGRATION_V3_SQL),
    (4, MIGRATION_V4_SQL),
    (5, MIGRATION_V5_SQL),
    (6, MIGRATION_V6_SQL),
    (7, MIGRATION_V7_SQL),
];

const FTS_STOPWORDS_ES: &[&str] = &[
    "a", "al", "con", "de", "del", "el", "en", "la", "las", "lo", "los", "o", "para", "por", "sin",
    "un", "una", "unas", "unos", "y",
];

/// Errores tipados y serializables de la capa de persistencia SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum DbError {
    #[error("error de dominio: {0}")]
    Domain(#[from] DomainError),

    #[error("error de SQLite: {0}")]
    Sqlite(String),

    #[error("error de serialización JSON: {0}")]
    Serialization(String),

    #[error("valor numérico fuera de rango en columna '{column}': {detail}")]
    NumericConversion { column: String, detail: String },

    #[error("valor inválido para family_rating ({0}): debe estar entre 1 y 5")]
    InvalidRating(u8),

    #[error("receta no encontrada o eliminada: {0}")]
    RecipeNotFound(String),

    #[error("la receta es de un buzón y no se puede cambiar: {0}")]
    ReadOnlyRecipe(String),

    #[error("dimensión de vector inválida: se esperaban {expected} bytes, recibidos {actual}")]
    InvalidVectorBlob { expected: usize, actual: usize },

    #[error("la receta importada entra en conflicto con «{existing_title}» y falta elegir cómo resolverlo")]
    ImportConflictUnresolved {
        existing_recipe_id: String,
        existing_title: String,
    },

    #[error("esta base de datos fue creada por una versión más nueva de la aplicación (versión de esquema {found}, máximo soportado {supported})")]
    SchemaTooNew { found: i32, supported: i32 },
}

impl From<rusqlite::Error> for DbError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err.to_string())
    }
}

impl From<serde_json::Error> for DbError {
    fn from(err: serde_json::Error) -> Self {
        Self::Serialization(err.to_string())
    }
}

/// Datos de entrada para guardar o actualizar una receta de forma transaccional.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveRecipeInput {
    pub doc: RecipeDocV1,
    pub source_type: SourceType,
    pub source_url: Option<String>,
    pub extraction_engine: ExtractionEngine,
    pub dietary_flags: Vec<String>,
    pub nutrition_per_serving_json: Option<String>,
    pub family_rating: Option<u8>,
    pub tags: Vec<String>,
    pub timestamp_unix: Option<i64>,
    /// Atribución familiar de quien compartió la receta (`SHARING_SPEC.md` §5), si llegó por compartición.
    #[serde(default)]
    pub shared_by: Option<String>,
    /// `id` de la receta local de la que esta es variante familiar, si se guardó como tal.
    #[serde(default)]
    pub variant_of_recipe_id: Option<String>,
}

impl SaveRecipeInput {
    pub fn from_doc(doc: RecipeDocV1) -> Self {
        Self {
            doc,
            source_type: SourceType::Manual,
            source_url: None,
            extraction_engine: ExtractionEngine::RustHeuristic,
            dietary_flags: Vec::new(),
            nutrition_per_serving_json: None,
            family_rating: None,
            tags: Vec::new(),
            timestamp_unix: None,
            shared_by: None,
            variant_of_recipe_id: None,
        }
    }
}

/// Receta hidratada desde SQLite con todos sus metadatos, ingredientes y pasos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredRecipe {
    pub doc: RecipeDocV1,
    pub slug: String,
    pub source_type: SourceType,
    pub source_url: Option<String>,
    pub extraction_engine: ExtractionEngine,
    pub total_minutes: u16,
    pub dietary_flags: Vec<String>,
    pub nutrition_per_serving_json: Option<String>,
    pub times_cooked: u32,
    pub family_rating: Option<u8>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub shared_by: Option<String>,
    #[serde(default)]
    pub variant_of_recipe_id: Option<String>,
}

/// Resultado de búsqueda léxica FTS5 ordenado por relevancia BM25.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FtsSearchHit {
    pub recipe_id: String,
    pub title: String,
    pub dish_category: DishCategory,
    pub total_minutes: u16,
    pub bm25_score: f64,
}

/// Envoltorio seguro sobre la conexión local SQLite.
pub struct Database {
    conn: Connection,
}

impl Database {
    /// Abre (o crea) un archivo SQLite en disco, activa `foreign_keys` y aplica migraciones.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let conn = Connection::open(path)?;
        let mut db = Self { conn };
        db.configure_and_migrate()?;
        Ok(db)
    }

    /// Abre un archivo SQLite existente en modo solo lectura (ej. `assets/nutrition_seed.sqlite`).
    pub fn open_readonly(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        register_vector_functions(&conn)?;
        Ok(Self { conn })
    }

    /// Crea una base de datos SQLite en memoria con todas las migraciones aplicadas.
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let mut db = Self { conn };
        db.configure_and_migrate()?;
        Ok(db)
    }

    /// Referencia de solo lectura a la conexión subyacente.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Referencia mutable a la conexión subyacente (p. ej. para copia en línea `rusqlite::backup`).
    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    fn configure_and_migrate(&mut self) -> Result<(), DbError> {
        register_vector_functions(&self.conn)?;

        self.conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS schema_migrations (
                 version INTEGER PRIMARY KEY,
                 applied_at INTEGER NOT NULL
             );",
        )?;

        let current_version: i32 = self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;

        let supported_version = MIGRATIONS.iter().map(|(v, _)| *v).max().unwrap_or(0);
        if current_version > supported_version {
            return Err(DbError::SchemaTooNew {
                found: current_version,
                supported: supported_version,
            });
        }

        for (version, sql) in MIGRATIONS {
            if current_version < *version {
                let tx = self.conn.transaction()?;
                tx.execute_batch(sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                    params![*version, current_unix_timestamp()],
                )?;
                tx.commit()?;
            }
        }

        ensure_food_catalog_provenance_columns(&mut self.conn)?;
        ensure_app_settings_table(&mut self.conn)?;
        ensure_pending_sync_outbox_table(&mut self.conn)?;
        ensure_sync_delta_counters_table(&mut self.conn)?;
        ensure_collaborative_mailboxes_table(&mut self.conn)?;

        Ok(())
    }

    /// Lee un ajuste persistido en la tabla `app_settings` por clave.
    pub fn get_app_setting(&self, key: &str) -> Result<Option<String>, DbError> {
        self.conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(DbError::from)
    }

    /// Inserta o actualiza un ajuste persistido en la tabla `app_settings`.
    pub fn set_app_setting(&mut self, key: &str, value: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Importa transaccionalmente `food_catalog` y `culinary_substitutions` desde un archivo SQLite semilla.
    pub fn import_seed_from_sqlite(
        &mut self,
        seed_path: impl AsRef<Path>,
    ) -> Result<(usize, usize), DbError> {
        let seed_db = Self::open_readonly(seed_path)?;
        let foods = seed_db.list_food_catalog()?;
        let subs = seed_db.list_culinary_substitutions(None)?;
        let foods_count = self.upsert_food_catalog(&foods)?;
        let subs_count = self.upsert_culinary_substitutions(&subs)?;
        Ok((foods_count, subs_count))
    }

    /// Inserta o actualiza un lote de alimentos en `food_catalog` dentro de una única transacción.
    pub fn upsert_food_catalog(&mut self, entries: &[FoodCatalogEntry]) -> Result<usize, DbError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO food_catalog (
                    food_id, name_es, aliases_es, density_g_per_ml, avg_unit_weight_g,
                    culinary_role, flavor_contribution_json, kcal_100g, protein_g, carbs_g,
                    sugars_g, fat_g, saturated_fat_g, fiber_g, sodium_mg, allergens_json,
                    source, source_ref
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5,
                    ?6, ?7, ?8, ?9, ?10,
                    ?11, ?12, ?13, ?14, ?15, ?16,
                    ?17, ?18
                 )
                 ON CONFLICT(food_id) DO UPDATE SET
                    name_es = excluded.name_es,
                    aliases_es = excluded.aliases_es,
                    density_g_per_ml = excluded.density_g_per_ml,
                    avg_unit_weight_g = excluded.avg_unit_weight_g,
                    culinary_role = excluded.culinary_role,
                    flavor_contribution_json = excluded.flavor_contribution_json,
                    kcal_100g = excluded.kcal_100g,
                    protein_g = excluded.protein_g,
                    carbs_g = excluded.carbs_g,
                    sugars_g = excluded.sugars_g,
                    fat_g = excluded.fat_g,
                    saturated_fat_g = excluded.saturated_fat_g,
                    fiber_g = excluded.fiber_g,
                    sodium_mg = excluded.sodium_mg,
                    allergens_json = excluded.allergens_json,
                    source = excluded.source,
                    source_ref = excluded.source_ref",
            )?;

            for entry in entries {
                let aliases_csv = entry.aliases_es.join(",");
                let flavor_json = serde_json::to_string(&entry.flavor_contribution)?;
                let allergens_json = serde_json::to_string(&entry.allergens)?;
                stmt.execute(params![
                    entry.food_id,
                    entry.name_es,
                    aliases_csv,
                    entry.density_g_per_ml,
                    entry.avg_unit_weight_g,
                    entry.culinary_role.as_str(),
                    flavor_json,
                    entry.kcal_100g,
                    entry.protein_g,
                    entry.carbs_g,
                    entry.sugars_g,
                    entry.fat_g,
                    entry.saturated_fat_g,
                    entry.fiber_g,
                    entry.sodium_mg,
                    allergens_json,
                    entry.source,
                    entry.source_ref,
                ])?;
            }
        }
        tx.commit()?;
        Ok(entries.len())
    }

    /// Lee todas las entradas del catálogo nutricional ordenadas por `food_id`.
    pub fn list_food_catalog(&self) -> Result<Vec<FoodCatalogEntry>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT food_id, name_es, aliases_es, COALESCE(density_g_per_ml, 1.0), avg_unit_weight_g,
                    culinary_role, flavor_contribution_json, kcal_100g, protein_g, carbs_g,
                    sugars_g, fat_g, saturated_fat_g, fiber_g, sodium_mg, allergens_json,
                    source, source_ref
             FROM food_catalog
             ORDER BY food_id ASC",
        )?;

        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(decode_food_row(row)?);
        }
        Ok(out)
    }

    /// Obtiene un alimento concreto por su `food_id`.
    pub fn get_food_by_id(&self, food_id: &str) -> Result<Option<FoodCatalogEntry>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT food_id, name_es, aliases_es, COALESCE(density_g_per_ml, 1.0), avg_unit_weight_g,
                    culinary_role, flavor_contribution_json, kcal_100g, protein_g, carbs_g,
                    sugars_g, fat_g, saturated_fat_g, fiber_g, sodium_mg, allergens_json,
                    source, source_ref
             FROM food_catalog
             WHERE food_id = ?1",
        )?;

        let mut rows = stmt.query(params![food_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(decode_food_row(row)?)),
            None => Ok(None),
        }
    }

    /// Inserta o actualiza reglas verificadas en `culinary_substitutions` de forma transaccional.
    pub fn upsert_culinary_substitutions(
        &mut self,
        substitutions: &[CulinarySubstitution],
    ) -> Result<usize, DbError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO culinary_substitutions (
                    id, target_goal, from_food_id, from_culinary_role,
                    replacement_text_es, gram_ratio, technique_note_es
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                    target_goal = excluded.target_goal,
                    from_food_id = excluded.from_food_id,
                    from_culinary_role = excluded.from_culinary_role,
                    replacement_text_es = excluded.replacement_text_es,
                    gram_ratio = excluded.gram_ratio,
                    technique_note_es = excluded.technique_note_es",
            )?;

            for sub in substitutions {
                let role_str = sub.from_culinary_role.map(|r| r.as_str().to_string());
                stmt.execute(params![
                    sub.id,
                    sub.target_goal.as_str(),
                    sub.from_food_id,
                    role_str,
                    sub.replacement_text_es,
                    sub.gram_ratio,
                    sub.technique_note_es,
                ])?;
            }
        }
        tx.commit()?;
        Ok(substitutions.len())
    }

    /// Lista las reglas de sustitución culinaria, opcionalmente filtradas por objetivo (`target_goal`).
    pub fn list_culinary_substitutions(
        &self,
        goal: Option<SubstitutionGoal>,
    ) -> Result<Vec<CulinarySubstitution>, DbError> {
        let mut out = Vec::new();
        if let Some(target_goal) = goal {
            let mut stmt = self.conn.prepare(
                "SELECT id, target_goal, from_food_id, from_culinary_role,
                        replacement_text_es, gram_ratio, technique_note_es
                 FROM culinary_substitutions
                 WHERE target_goal = ?1
                 ORDER BY id ASC",
            )?;
            let mut rows = stmt.query(params![target_goal.as_str()])?;
            while let Some(row) = rows.next()? {
                out.push(decode_substitution_row(row)?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, target_goal, from_food_id, from_culinary_role,
                        replacement_text_es, gram_ratio, technique_note_es
                 FROM culinary_substitutions
                 ORDER BY id ASC",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                out.push(decode_substitution_row(row)?);
            }
        }
        Ok(out)
    }

    /// Guarda o actualiza una receta completa (`recipes`, `recipe_ingredients`, `recipe_steps`, `recipes_fts`)
    /// en una única transacción atómica.
    pub fn save_recipe(&mut self, input: &SaveRecipeInput) -> Result<StoredRecipe, DbError> {
        let tx = self.conn.transaction()?;
        let stored = Self::save_recipe_in_tx(&tx, input)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Actualiza una receta activa existente archivando antes su versión previa en `recipe_history`
    /// dentro de la misma transacción. Rechaza documentos inválidos sin modificar nada.
    pub fn update_recipe(&mut self, input: &SaveRecipeInput) -> Result<StoredRecipe, DbError> {
        input.doc.validate()?;
        if let Some(rating) = input.family_rating {
            if !(1..=5).contains(&rating) {
                return Err(DbError::InvalidRating(rating));
            }
        }

        let tx = self.conn.transaction()?;
        let previous: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT raw_json, shared_by FROM recipes WHERE id = ?1 AND deleted_at IS NULL",
                params![input.doc.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let (prev_raw_json, prev_shared_by) =
            previous.ok_or_else(|| DbError::RecipeNotFound(input.doc.id.clone()))?;

        let now = input.timestamp_unix.unwrap_or_else(current_unix_timestamp);
        tx.execute(
            "INSERT INTO recipe_history (id, recipe_id, raw_json, shared_by, reason, replaced_at)
             VALUES (?1, ?2, ?3, ?4, 'manual_edit', ?5)",
            params![
                new_uuid_v7(),
                input.doc.id,
                prev_raw_json,
                prev_shared_by,
                now
            ],
        )?;

        let stored = Self::save_recipe_in_tx(&tx, input)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Igual que [`Database::save_recipe`] pero dentro de una transacción ya abierta, para poder
    /// combinarlo de forma atómica con otras escrituras (p. ej. archivar la versión anterior al importar).
    ///
    /// Rechaza las recetas de solo lectura y deja pendiente de enviar las que están en un buzón.
    pub(crate) fn save_recipe_in_tx(
        tx: &Transaction<'_>,
        input: &SaveRecipeInput,
    ) -> Result<StoredRecipe, DbError> {
        spaces::ensure_recipe_editable(tx, &input.doc.id)?;
        let stored = Self::write_recipe_in_tx(tx, input)?;
        spaces::mark_recipe_changed(tx, &input.doc.id)?;
        Ok(stored)
    }

    fn write_recipe_in_tx(
        tx: &Transaction<'_>,
        input: &SaveRecipeInput,
    ) -> Result<StoredRecipe, DbError> {
        input.doc.validate()?;
        if let Some(rating) = input.family_rating {
            if !(1..=5).contains(&rating) {
                return Err(DbError::InvalidRating(rating));
            }
        }

        let now = input.timestamp_unix.unwrap_or_else(current_unix_timestamp);
        let slug = input.doc.slug();
        let flavor_json = serde_json::to_string(&input.doc.flavors)?;
        let dietary_json = serde_json::to_string(&input.dietary_flags)?;
        let raw_json = serde_json::to_string(&input.doc)?;

        let existing_meta: Option<(i64, u32)> = tx
            .query_row(
                "SELECT created_at, times_cooked FROM recipes WHERE id = ?1",
                params![input.doc.id],
                |row| {
                    let created: i64 = row.get(0)?;
                    let cooked: u32 = row.get(1)?;
                    Ok((created, cooked))
                },
            )
            .optional()?;

        let (created_at, times_cooked) = existing_meta.unwrap_or((now, 0));

        tx.execute(
            "INSERT INTO recipes (
                id, slug, title, author_note, source_type, source_url, extraction_engine,
                servings_base, prep_minutes, cook_minutes, difficulty, dish_category,
                flavor_profile_json, dietary_flags_json, nutrition_per_serving_json,
                times_cooked, family_rating, raw_json, created_at, updated_at, deleted_at,
                shared_by, variant_of_recipe_id
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20, NULL,
                ?21, ?22
             )
             ON CONFLICT(id) DO UPDATE SET
                slug = excluded.slug,
                title = excluded.title,
                author_note = excluded.author_note,
                source_type = excluded.source_type,
                source_url = excluded.source_url,
                extraction_engine = excluded.extraction_engine,
                servings_base = excluded.servings_base,
                prep_minutes = excluded.prep_minutes,
                cook_minutes = excluded.cook_minutes,
                difficulty = excluded.difficulty,
                dish_category = excluded.dish_category,
                flavor_profile_json = excluded.flavor_profile_json,
                dietary_flags_json = excluded.dietary_flags_json,
                nutrition_per_serving_json = excluded.nutrition_per_serving_json,
                family_rating = excluded.family_rating,
                raw_json = excluded.raw_json,
                updated_at = excluded.updated_at,
                deleted_at = NULL,
                shared_by = excluded.shared_by,
                variant_of_recipe_id = excluded.variant_of_recipe_id",
            params![
                input.doc.id,
                slug,
                input.doc.title,
                input.doc.author_note,
                input.source_type.as_str(),
                input.source_url,
                input.extraction_engine.as_str(),
                i64::from(input.doc.servings_base),
                i64::from(input.doc.prep_minutes),
                i64::from(input.doc.cook_minutes),
                input.doc.difficulty.as_str(),
                input.doc.category.as_str(),
                flavor_json,
                dietary_json,
                input.nutrition_per_serving_json,
                i64::from(times_cooked),
                input.family_rating.map(i64::from),
                raw_json,
                created_at,
                now,
                input.shared_by,
                input.variant_of_recipe_id,
            ],
        )?;

        tx.execute(
            "DELETE FROM recipe_ingredients WHERE recipe_id = ?1",
            params![input.doc.id],
        )?;
        {
            let mut ing_stmt = tx.prepare(
                "INSERT INTO recipe_ingredients (
                    id, recipe_id, sort_order, display_text, canonical_food_id,
                    quantity_value, quantity_unit, normalized_grams, scaling_mode, optional
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;

            for (idx, ing) in input.doc.ingredients.iter().enumerate() {
                let sort_order = i64::try_from(idx).map_err(|e| DbError::NumericConversion {
                    column: "sort_order".to_string(),
                    detail: e.to_string(),
                })?;
                ing_stmt.execute(params![
                    ing.id,
                    input.doc.id,
                    sort_order,
                    ing.display_text,
                    ing.canonical_food_id,
                    ing.quantity_value,
                    ing.quantity_unit,
                    ing.normalized_grams,
                    ing.scaling_mode.as_str(),
                    i64::from(u8::from(ing.optional)),
                ])?;
            }
        }

        tx.execute(
            "DELETE FROM recipe_steps WHERE recipe_id = ?1",
            params![input.doc.id],
        )?;
        {
            let mut step_stmt = tx.prepare(
                "INSERT INTO recipe_steps (
                    id, recipe_id, step_number, instruction, timer_seconds, temperature_celsius
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;

            for step in &input.doc.steps {
                step_stmt.execute(params![
                    new_uuid_v7(),
                    input.doc.id,
                    i64::from(step.step_number),
                    step.instruction,
                    step.timer_seconds.map(i64::from),
                    step.temperature_celsius.map(i64::from),
                ])?;
            }
        }

        let ingredients_text = input
            .doc
            .ingredients
            .iter()
            .map(|i| i.display_text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let mut all_tags = input.tags.clone();
        all_tags.extend(input.dietary_flags.iter().cloned());
        all_tags.push(input.doc.category.as_str().to_string());
        let tags_text = all_tags.join(" ");

        tx.execute(
            "DELETE FROM recipes_fts WHERE recipe_id = ?1",
            params![input.doc.id],
        )?;
        tx.execute(
            "INSERT INTO recipes_fts (recipe_id, title, ingredients_text, author_note, tags_text)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                input.doc.id,
                input.doc.title,
                ingredients_text,
                input.doc.author_note.as_deref().unwrap_or(""),
                tags_text,
            ],
        )?;

        let total_minutes = input
            .doc
            .prep_minutes
            .saturating_add(input.doc.cook_minutes);
        Ok(StoredRecipe {
            doc: input.doc.clone(),
            slug,
            source_type: input.source_type,
            source_url: input.source_url.clone(),
            extraction_engine: input.extraction_engine,
            total_minutes,
            dietary_flags: input.dietary_flags.clone(),
            nutrition_per_serving_json: input.nutrition_per_serving_json.clone(),
            times_cooked,
            family_rating: input.family_rating,
            created_at,
            updated_at: now,
            shared_by: input.shared_by.clone(),
            variant_of_recipe_id: input.variant_of_recipe_id.clone(),
        })
    }

    /// Recupera una receta activa por su `id`, reconstruyendo ingredientes y pasos desde sus tablas normalizadas.
    pub fn get_recipe(&self, recipe_id: &str) -> Result<Option<StoredRecipe>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, slug, title, author_note, source_type, source_url, extraction_engine,
                    servings_base, prep_minutes, cook_minutes, total_minutes, difficulty,
                    dish_category, flavor_profile_json, dietary_flags_json,
                    nutrition_per_serving_json, times_cooked, family_rating,
                    created_at, updated_at, shared_by, variant_of_recipe_id
             FROM recipes
             WHERE id = ?1 AND deleted_at IS NULL",
        )?;

        let mut rows = stmt.query(params![recipe_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };

        let id: String = row.get(0)?;
        let slug: String = row.get(1)?;
        let title: String = row.get(2)?;
        let author_note: Option<String> = row.get(3)?;
        let source_type_str: String = row.get(4)?;
        let source_url: Option<String> = row.get(5)?;
        let engine_str: String = row.get(6)?;
        let servings_i64: i64 = row.get(7)?;
        let prep_i64: i64 = row.get(8)?;
        let cook_i64: i64 = row.get(9)?;
        let difficulty_str: String = row.get(11)?;
        let category_str: String = row.get(12)?;
        let flavor_json: String = row.get(13)?;
        let dietary_json: String = row.get(14)?;
        let nutrition_json: Option<String> = row.get(15)?;
        let times_cooked_i64: i64 = row.get(16)?;
        let family_rating_i64: Option<i64> = row.get(17)?;
        let created_at: i64 = row.get(18)?;
        let updated_at: i64 = row.get(19)?;
        let shared_by: Option<String> = row.get(20)?;
        let variant_of_recipe_id: Option<String> = row.get(21)?;

        let ingredients = self.load_recipe_ingredients(&id)?;
        let steps = self.load_recipe_steps(&id)?;

        let servings_base = u8::try_from(servings_i64).map_err(|e| DbError::NumericConversion {
            column: "servings_base".to_string(),
            detail: e.to_string(),
        })?;
        let prep_minutes = u16::try_from(prep_i64).map_err(|e| DbError::NumericConversion {
            column: "prep_minutes".to_string(),
            detail: e.to_string(),
        })?;
        let cook_minutes = u16::try_from(cook_i64).map_err(|e| DbError::NumericConversion {
            column: "cook_minutes".to_string(),
            detail: e.to_string(),
        })?;
        // Fila guardada antes de que `RecipeDocV1::validate` limitase la suma: se ajustan los dos
        // tiempos para que el documento cargado sea válido y se pueda escalar, compartir, exportar
        // y volver a guardar.
        let (prep_minutes, cook_minutes) = fit_phase_minutes_to_total(prep_minutes, cook_minutes);
        let times_cooked =
            u32::try_from(times_cooked_i64).map_err(|e| DbError::NumericConversion {
                column: "times_cooked".to_string(),
                detail: e.to_string(),
            })?;
        let family_rating = match family_rating_i64 {
            Some(v) => Some(u8::try_from(v).map_err(|e| DbError::NumericConversion {
                column: "family_rating".to_string(),
                detail: e.to_string(),
            })?),
            None => None,
        };

        let flavors: FlavorProfile = serde_json::from_str(&flavor_json)?;
        let dietary_flags: Vec<String> = serde_json::from_str(&dietary_json)?;

        let doc = RecipeDocV1 {
            schema_version: RECIPE_SCHEMA_VERSION_V1,
            id,
            title,
            author_note,
            servings_base,
            prep_minutes,
            cook_minutes,
            difficulty: Difficulty::from_str(&difficulty_str)?,
            category: DishCategory::from_str(&category_str)?,
            flavors,
            ingredients,
            steps,
        };

        Ok(Some(StoredRecipe {
            total_minutes: doc.total_minutes(),
            doc,
            slug,
            source_type: SourceType::from_str(&source_type_str)?,
            source_url,
            extraction_engine: ExtractionEngine::from_str(&engine_str)?,
            dietary_flags,
            nutrition_per_serving_json: nutrition_json,
            times_cooked,
            family_rating,
            created_at,
            updated_at,
            shared_by,
            variant_of_recipe_id,
        }))
    }

    /// Lista todas las recetas activas ordenadas de más reciente a más antigua.
    pub fn list_active_recipes(&self) -> Result<Vec<StoredRecipe>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM recipes WHERE deleted_at IS NULL ORDER BY updated_at DESC, id ASC",
        )?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut recipes = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(stored) = self.get_recipe(&id)? {
                recipes.push(stored);
            }
        }
        Ok(recipes)
    }

    /// Marca una receta como eliminada (`deleted_at`) y la retira de los índices FTS5 y vectorial.
    pub fn soft_delete_recipe(
        &mut self,
        recipe_id: &str,
        deleted_at_unix: Option<i64>,
    ) -> Result<bool, DbError> {
        let ts = deleted_at_unix.unwrap_or_else(current_unix_timestamp);
        let tx = self.conn.transaction()?;
        spaces::ensure_recipe_editable(&tx, recipe_id)?;
        let affected = tx.execute(
            "UPDATE recipes SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![recipe_id, ts],
        )?;
        tx.execute(
            "DELETE FROM recipes_fts WHERE recipe_id = ?1",
            params![recipe_id],
        )?;
        tx.execute(
            "DELETE FROM recipes_vec WHERE recipe_id = ?1",
            params![recipe_id],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }

    /// Fija o limpia la valoración familiar (`1..=5`) de una receta activa.
    pub fn set_family_rating(
        &mut self,
        recipe_id: &str,
        rating: Option<u8>,
    ) -> Result<StoredRecipe, DbError> {
        if let Some(value) = rating {
            if !(1..=5).contains(&value) {
                return Err(DbError::InvalidRating(value));
            }
        }
        let now = current_unix_timestamp();
        let affected = self.conn.execute(
            "UPDATE recipes SET family_rating = ?2, updated_at = ?3
             WHERE id = ?1 AND deleted_at IS NULL",
            params![recipe_id, rating.map(i64::from), now],
        )?;
        if affected == 0 {
            return Err(DbError::RecipeNotFound(recipe_id.to_string()));
        }
        self.get_recipe(recipe_id)?
            .ok_or_else(|| DbError::RecipeNotFound(recipe_id.to_string()))
    }

    /// Incrementa en 1 el contador `times_cooked` de una receta activa.
    pub fn increment_times_cooked(&mut self, recipe_id: &str) -> Result<StoredRecipe, DbError> {
        let now = current_unix_timestamp();
        let affected = self.conn.execute(
            "UPDATE recipes SET times_cooked = times_cooked + 1, updated_at = ?2
             WHERE id = ?1 AND deleted_at IS NULL",
            params![recipe_id, now],
        )?;
        if affected == 0 {
            return Err(DbError::RecipeNotFound(recipe_id.to_string()));
        }
        self.get_recipe(recipe_id)?
            .ok_or_else(|| DbError::RecipeNotFound(recipe_id.to_string()))
    }

    /// Guarda una receta y su embedding `FLOAT[256]` de manera coordinada.
    pub fn save_recipe_with_embedding(
        &mut self,
        input: &SaveRecipeInput,
        embedding: &[f32; VECTOR_DIMS],
    ) -> Result<StoredRecipe, DbError> {
        let stored = self.save_recipe(input)?;
        self.upsert_recipe_embedding(&stored.doc.id, embedding)?;
        Ok(stored)
    }

    /// Inserta o actualiza el vector `FLOAT[256]` de una receta en `recipes_vec`.
    pub fn upsert_recipe_embedding(
        &mut self,
        recipe_id: &str,
        embedding: &[f32; VECTOR_DIMS],
    ) -> Result<(), DbError> {
        let blob = encode_f32_vec_le(embedding);
        self.conn.execute(
            "INSERT INTO recipes_vec (recipe_id, embedding)
             VALUES (?1, ?2)
             ON CONFLICT(recipe_id) DO UPDATE SET embedding = excluded.embedding",
            params![recipe_id, blob],
        )?;
        Ok(())
    }

    /// Recupera el vector `FLOAT[256]` almacenado para una receta si existe.
    pub fn get_recipe_embedding(
        &self,
        recipe_id: &str,
    ) -> Result<Option<[f32; VECTOR_DIMS]>, DbError> {
        let blob_opt: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT embedding FROM recipes_vec WHERE recipe_id = ?1",
                params![recipe_id],
                |row| row.get(0),
            )
            .optional()?;

        match blob_opt {
            Some(blob) => {
                let decoded = decode_f32_vec_le(&blob).ok_or(DbError::InvalidVectorBlob {
                    expected: VECTOR_BLOB_BYTES,
                    actual: blob.len(),
                })?;
                Ok(Some(decoded))
            }
            None => Ok(None),
        }
    }

    /// Búsqueda vectorial pura sobre `recipes_vec` usando la función escalar SQLite `vec_distance_cosine`
    /// y aplicando filtros explícitos de tiempo, sabor, categoría y dieta.
    pub fn search_recipes_vector(
        &self,
        query_embedding: &[f32; VECTOR_DIMS],
        filters: &SearchFilters,
        limit: usize,
    ) -> Result<Vec<VectorSearchHit>, DbError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let query_blob = encode_f32_vec_le(query_embedding);
        let mut stmt = self.conn.prepare(
            "SELECT r.id, r.title, r.dish_category, r.total_minutes,
                    r.flavor_profile_json, r.dietary_flags_json,
                    COALESCE(f.ingredients_text, ''),
                    vec_cosine_similarity(v.embedding, ?1) AS sim,
                    vec_distance_cosine(v.embedding, ?1) AS dist
             FROM recipes_vec v
             INNER JOIN recipes r ON r.id = v.recipe_id
             LEFT JOIN recipes_fts f ON f.recipe_id = r.id
             WHERE r.deleted_at IS NULL
             ORDER BY dist ASC",
        )?;

        let mut rows = stmt.query(params![query_blob])?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let recipe_id: String = row.get(0)?;
            let title: String = row.get(1)?;
            let cat_str: String = row.get(2)?;
            let total_i64: i64 = row.get(3)?;
            let flavor_json: String = row.get(4)?;
            let dietary_json: String = row.get(5)?;
            let ing_text: String = row.get(6)?;
            let sim: f64 = row.get(7)?;
            let dist: f64 = row.get(8)?;
            if !sim.is_finite() || sim < DEFAULT_MIN_VECTOR_COSINE_SIMILARITY {
                continue;
            }

            let category = DishCategory::from_str(&cat_str)?;
            let total_minutes = total_minutes_from_row(total_i64);
            let flavors: FlavorProfile = serde_json::from_str(&flavor_json)?;
            let dietary_flags: Vec<String> = serde_json::from_str(&dietary_json)?;
            let ing_norm = normalize_search_text(&ing_text);

            if !recipe_matches_filters(
                category,
                total_minutes,
                &flavors,
                &dietary_flags,
                &ing_norm,
                filters,
            ) {
                continue;
            }

            hits.push(VectorSearchHit {
                recipe_id,
                title,
                dish_category: category,
                total_minutes,
                cosine_similarity: sim,
                cosine_distance: dist,
            });
            if hits.len() >= limit {
                break;
            }
        }

        Ok(hits)
    }

    /// Motor de búsqueda híbrida en lenguaje natural (`SPEC.md` §6.3):
    /// 1. Extrae filtros explícitos (`total_minutes`, `spicy`, `category`, exclusiones dietéticas/alérgenos).
    /// 2. Ejecuta búsqueda léxica FTS5 filtrada (`BM25`).
    /// 3. Ejecuta búsqueda semántica vectorial filtrada (`FLOAT[256]` distancia coseno).
    /// 4. Fusiona ambos rankings mediante `Reciprocal Rank Fusion` (`RRF`, `k = 60`).
    pub fn search_recipes_hybrid_rrf(
        &self,
        raw_query: &str,
        query_embedding: Option<&[f32; VECTOR_DIMS]>,
        limit: usize,
    ) -> Result<(ExtractedQuery, Vec<HybridSearchHit>), DbError> {
        let extracted = extract_explicit_filters(raw_query);
        if limit == 0 {
            return Ok((extracted, Vec::new()));
        }

        let candidate_depth = limit.saturating_mul(4).max(30);
        let fts_candidates = self.fts_filtered_candidates(
            &extracted.lexical_query,
            &extracted.filters,
            candidate_depth,
        )?;
        let vec_candidates = match query_embedding {
            Some(emb) => self.search_recipes_vector(emb, &extracted.filters, candidate_depth)?,
            None => Vec::new(),
        };

        #[derive(Clone)]
        struct AccEntry {
            title: String,
            category: DishCategory,
            total_minutes: u16,
            fts_rank: Option<usize>,
            vec_rank: Option<usize>,
            cosine_similarity: Option<f64>,
            rrf_score: f64,
        }

        let mut merged: HashMap<String, AccEntry> = HashMap::new();

        for (idx, fts_hit) in fts_candidates.iter().enumerate() {
            let rank = idx + 1;
            let rrf = 1.0 / (DEFAULT_RRF_K + rank as f64);
            merged.insert(
                fts_hit.recipe_id.clone(),
                AccEntry {
                    title: fts_hit.title.clone(),
                    category: fts_hit.dish_category,
                    total_minutes: fts_hit.total_minutes,
                    fts_rank: Some(rank),
                    vec_rank: None,
                    cosine_similarity: None,
                    rrf_score: rrf,
                },
            );
        }

        for (idx, vec_hit) in vec_candidates.iter().enumerate() {
            let rank = idx + 1;
            let rrf = (1.0 / (DEFAULT_RRF_K + rank as f64)) + (vec_hit.cosine_similarity * 1e-5);
            merged
                .entry(vec_hit.recipe_id.clone())
                .and_modify(|entry| {
                    entry.vec_rank = Some(rank);
                    entry.cosine_similarity = Some(vec_hit.cosine_similarity);
                    entry.rrf_score += rrf;
                })
                .or_insert_with(|| AccEntry {
                    title: vec_hit.title.clone(),
                    category: vec_hit.dish_category,
                    total_minutes: vec_hit.total_minutes,
                    fts_rank: None,
                    vec_rank: Some(rank),
                    cosine_similarity: Some(vec_hit.cosine_similarity),
                    rrf_score: rrf,
                });
        }

        if extracted.lexical_query.is_empty() {
            for stored in self.list_active_recipes()? {
                if merged.contains_key(&stored.doc.id) {
                    continue;
                }
                let ing_text = stored
                    .doc
                    .ingredients
                    .iter()
                    .map(|i| i.display_text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let ing_norm = normalize_search_text(&ing_text);
                if recipe_matches_filters(
                    stored.doc.category,
                    stored.total_minutes,
                    &stored.doc.flavors,
                    &stored.dietary_flags,
                    &ing_norm,
                    &extracted.filters,
                ) {
                    let rank = merged.len() + 1;
                    merged.insert(
                        stored.doc.id.clone(),
                        AccEntry {
                            title: stored.doc.title,
                            category: stored.doc.category,
                            total_minutes: stored.total_minutes,
                            fts_rank: None,
                            vec_rank: None,
                            cosine_similarity: None,
                            rrf_score: 1.0 / (DEFAULT_RRF_K + rank as f64),
                        },
                    );
                }
            }
        }

        let mut results: Vec<HybridSearchHit> = merged
            .into_iter()
            .map(|(recipe_id, acc)| HybridSearchHit {
                recipe_id,
                title: acc.title,
                dish_category: acc.category,
                total_minutes: acc.total_minutes,
                rrf_score: acc.rrf_score,
                fts_rank: acc.fts_rank,
                vec_rank: acc.vec_rank,
                cosine_similarity: acc.cosine_similarity,
            })
            .collect();

        results.sort_by(|a, b| {
            b.rrf_score
                .partial_cmp(&a.rrf_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.recipe_id.cmp(&b.recipe_id))
        });
        results.truncate(limit);

        Ok((extracted, results))
    }

    fn fts_filtered_candidates(
        &self,
        lexical_query: &str,
        filters: &SearchFilters,
        limit: usize,
    ) -> Result<Vec<FtsSearchHit>, DbError> {
        let Some(or_expr) = build_fts5_or_match_expression(lexical_query) else {
            return Ok(Vec::new());
        };

        let bm25_sql = recipes_fts_bm25_sql();
        let sql = format!(
            "SELECT r.id, r.title, r.dish_category, r.total_minutes,
                    r.flavor_profile_json, r.dietary_flags_json,
                    recipes_fts.ingredients_text,
                    {bm25_sql} AS score
             FROM recipes_fts
             INNER JOIN recipes r ON r.id = recipes_fts.recipe_id
             WHERE recipes_fts MATCH ?1 AND r.deleted_at IS NULL
             ORDER BY score ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;

        let mut rows = stmt.query(params![or_expr])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let recipe_id: String = row.get(0)?;
            let title: String = row.get(1)?;
            let cat_str: String = row.get(2)?;
            let total_i64: i64 = row.get(3)?;
            let flavor_json: String = row.get(4)?;
            let dietary_json: String = row.get(5)?;
            let ing_text: String = row.get(6)?;
            let bm25_score: f64 = row.get(7)?;

            let category = DishCategory::from_str(&cat_str)?;
            let total_minutes = total_minutes_from_row(total_i64);
            let flavors: FlavorProfile = serde_json::from_str(&flavor_json)?;
            let dietary_flags: Vec<String> = serde_json::from_str(&dietary_json)?;
            let ing_norm = normalize_search_text(&ing_text);

            if !recipe_matches_filters(
                category,
                total_minutes,
                &flavors,
                &dietary_flags,
                &ing_norm,
                filters,
            ) {
                continue;
            }

            out.push(FtsSearchHit {
                recipe_id,
                title,
                dish_category: category,
                total_minutes,
                bm25_score,
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// Búsqueda léxica FTS5 insensible a mayúsculas, acentos y diacríticos (`remove_diacritics 2`).
    pub fn search_recipes_fts(
        &self,
        raw_query: &str,
        limit: usize,
    ) -> Result<Vec<FtsSearchHit>, DbError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(fts_expr) = build_fts5_match_expression(raw_query) else {
            return Ok(Vec::new());
        };

        let limit_i64 = i64::try_from(limit).unwrap_or(50);
        let bm25_sql = recipes_fts_bm25_sql();
        let sql = format!(
            "SELECT r.id, r.title, r.dish_category, r.total_minutes, {bm25_sql} AS score
             FROM recipes_fts
             INNER JOIN recipes r ON r.id = recipes_fts.recipe_id
             WHERE recipes_fts MATCH ?1 AND r.deleted_at IS NULL
             ORDER BY score ASC
             LIMIT ?2"
        );
        let mut stmt = self.conn.prepare(&sql)?;

        let mut rows = stmt.query(params![fts_expr, limit_i64])?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let recipe_id: String = row.get(0)?;
            let title: String = row.get(1)?;
            let category_str: String = row.get(2)?;
            let total_i64: i64 = row.get(3)?;
            let bm25_score: f64 = row.get(4)?;
            let total_minutes = total_minutes_from_row(total_i64);

            hits.push(FtsSearchHit {
                recipe_id,
                title,
                dish_category: DishCategory::from_str(&category_str)?,
                total_minutes,
                bm25_score,
            });
        }
        Ok(hits)
    }

    fn load_recipe_ingredients(&self, recipe_id: &str) -> Result<Vec<IngredientItem>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, display_text, canonical_food_id, quantity_value, quantity_unit,
                    normalized_grams, scaling_mode, optional
             FROM recipe_ingredients
             WHERE recipe_id = ?1
             ORDER BY sort_order ASC",
        )?;
        let mut rows = stmt.query(params![recipe_id])?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            let scaling_str: String = row.get(6)?;
            let opt_int: i64 = row.get(7)?;
            items.push(IngredientItem {
                id: row.get(0)?,
                display_text: row.get(1)?,
                canonical_food_id: row.get(2)?,
                quantity_value: row.get(3)?,
                quantity_unit: row.get(4)?,
                normalized_grams: row.get(5)?,
                scaling_mode: ScalingMode::from_str(&scaling_str)?,
                optional: opt_int != 0,
            });
        }
        Ok(items)
    }

    fn load_recipe_steps(&self, recipe_id: &str) -> Result<Vec<StepItem>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT step_number, instruction, timer_seconds, temperature_celsius
             FROM recipe_steps
             WHERE recipe_id = ?1
             ORDER BY step_number ASC",
        )?;
        let mut rows = stmt.query(params![recipe_id])?;
        let mut steps = Vec::new();
        while let Some(row) = rows.next()? {
            let step_i64: i64 = row.get(0)?;
            let timer_i64: Option<i64> = row.get(2)?;
            let temp_i64: Option<i64> = row.get(3)?;

            let step_number = u16::try_from(step_i64).map_err(|e| DbError::NumericConversion {
                column: "step_number".to_string(),
                detail: e.to_string(),
            })?;
            let timer_seconds = match timer_i64 {
                Some(v) => Some(u32::try_from(v).map_err(|e| DbError::NumericConversion {
                    column: "timer_seconds".to_string(),
                    detail: e.to_string(),
                })?),
                None => None,
            };
            let temperature_celsius = match temp_i64 {
                Some(v) => Some(u16::try_from(v).map_err(|e| DbError::NumericConversion {
                    column: "temperature_celsius".to_string(),
                    detail: e.to_string(),
                })?),
                None => None,
            };

            steps.push(StepItem {
                step_number,
                instruction: row.get(1)?,
                timer_seconds,
                temperature_celsius,
            });
        }
        Ok(steps)
    }
}

/// Convierte a `u16` el `total_minutes` leído de SQLite. Una base creada antes de que
/// `RecipeDocV1::validate` limitase la suma de preparación y cocción puede contener filas cuyo total
/// no cabe en `u16`; se leen como [`MAX_TOTAL_MINUTES`] para que una sola fila no impida listar ni
/// buscar el resto de recetas.
fn total_minutes_from_row(total_i64: i64) -> u16 {
    u16::try_from(total_i64.clamp(0, i64::from(MAX_TOTAL_MINUTES))).unwrap_or(MAX_TOTAL_MINUTES)
}

fn decode_food_row(row: &rusqlite::Row<'_>) -> Result<FoodCatalogEntry, DbError> {
    let aliases_raw: String = row.get(2)?;
    let role_raw: String = row.get(5)?;
    let flavor_json: String = row.get(6)?;
    let allergens_json: String = row.get(15)?;

    let aliases_es = aliases_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let flavor_contribution: FlavorWeights = serde_json::from_str(&flavor_json)?;
    let allergens: Vec<String> = serde_json::from_str(&allergens_json)?;

    Ok(FoodCatalogEntry {
        food_id: row.get(0)?,
        name_es: row.get(1)?,
        aliases_es,
        density_g_per_ml: row.get(3)?,
        avg_unit_weight_g: row.get(4)?,
        culinary_role: CulinaryRole::from_str(&role_raw)?,
        flavor_contribution,
        kcal_100g: row.get(7)?,
        protein_g: row.get(8)?,
        carbs_g: row.get(9)?,
        sugars_g: row.get(10)?,
        fat_g: row.get(11)?,
        saturated_fat_g: row.get(12)?,
        fiber_g: row.get(13)?,
        sodium_mg: row.get(14)?,
        allergens,
        source: row.get::<_, Option<String>>(16)?.unwrap_or_default(),
        source_ref: row.get::<_, Option<String>>(17)?.unwrap_or_default(),
    })
}

fn ensure_food_catalog_provenance_columns(conn: &mut Connection) -> Result<(), DbError> {
    let (has_source, has_source_ref) = {
        let mut stmt = conn.prepare("PRAGMA table_info(food_catalog)")?;
        let mut rows = stmt.query([])?;
        let mut src = false;
        let mut src_ref = false;
        while let Some(row) = rows.next()? {
            let col_name: String = row.get(1)?;
            if col_name == "source" {
                src = true;
            } else if col_name == "source_ref" {
                src_ref = true;
            }
        }
        (src, src_ref)
    };

    if !has_source || !has_source_ref {
        let tx = conn.transaction()?;
        if !has_source {
            tx.execute_batch(
                "ALTER TABLE food_catalog ADD COLUMN source TEXT NOT NULL DEFAULT '';",
            )?;
        }
        if !has_source_ref {
            tx.execute_batch(
                "ALTER TABLE food_catalog ADD COLUMN source_ref TEXT NOT NULL DEFAULT '';",
            )?;
        }
        tx.commit()?;
    }
    Ok(())
}

fn ensure_app_settings_table(conn: &mut Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )?;
    Ok(())
}

fn ensure_pending_sync_outbox_table(conn: &mut Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS pending_sync_outbox (
            channel_id TEXT NOT NULL,
            recipe_id TEXT NOT NULL,
            op TEXT NOT NULL,
            updated_at INTEGER NOT NULL,
            revision INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY (channel_id, recipe_id)
        );",
    )?;
    Ok(())
}

/// Contadores de los deltas de cada canal: el último enviado por este dispositivo y el último
/// aceptado del navegador.
fn ensure_sync_delta_counters_table(conn: &mut Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_delta_counters (
            channel_id TEXT PRIMARY KEY,
            last_sent INTEGER NOT NULL,
            last_accepted INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

fn ensure_collaborative_mailboxes_table(conn: &mut Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS collaborative_mailboxes (
            box_id TEXT PRIMARY KEY,
            relay_base_url TEXT NOT NULL,
            secret_seed_b64 TEXT NOT NULL,
            owner_token_b64 TEXT NOT NULL,
            invite_url TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );",
    )?;
    Ok(())
}

fn decode_substitution_row(row: &rusqlite::Row<'_>) -> Result<CulinarySubstitution, DbError> {
    let goal_raw: String = row.get(1)?;
    let role_opt: Option<String> = row.get(3)?;
    let from_culinary_role = match role_opt {
        Some(ref s) if !s.trim().is_empty() => Some(CulinaryRole::from_str(s)?),
        _ => None,
    };

    Ok(CulinarySubstitution {
        id: row.get(0)?,
        target_goal: SubstitutionGoal::from_str(&goal_raw)?,
        from_food_id: row.get(2)?,
        from_culinary_role,
        replacement_text_es: row.get(4)?,
        gram_ratio: row.get(5)?,
        technique_note_es: row.get(6)?,
    })
}

/// Construye una expresión `MATCH` de FTS5 segura (sin posibilidad de error de sintaxis por signos)
/// normalizando NFD/NFC, eliminando preposiciones vacías y habilitando prefijos por palabra (`token*`).
pub fn build_fts5_match_expression(raw_query: &str) -> Option<String> {
    let normalized = normalize_search_text(raw_query);
    let raw_tokens: Vec<&str> = normalized.split_whitespace().collect();

    if raw_tokens.is_empty() {
        return None;
    }

    let meaningful: Vec<&str> = raw_tokens
        .iter()
        .copied()
        .filter(|tok| !FTS_STOPWORDS_ES.contains(tok))
        .collect();

    let selected: Vec<&str> = if meaningful.is_empty() {
        raw_tokens
    } else {
        meaningful
    };

    let expr = selected
        .into_iter()
        .map(|tok| format!("{tok}*"))
        .collect::<Vec<_>>()
        .join(" AND ");

    Some(expr)
}

/// Construye una expresión `MATCH` de FTS5 con operador `OR` para alimentar la rama léxica BM25 de RRF
/// en consultas largas en lenguaje natural (ej. *"cena ligera con pescado o verdura"*).
pub fn build_fts5_or_match_expression(raw_query: &str) -> Option<String> {
    let normalized = normalize_search_text(raw_query);
    let raw_tokens: Vec<&str> = normalized
        .split_whitespace()
        .filter(|tok| tok.len() >= 3)
        .collect();

    let meaningful: Vec<&str> = raw_tokens
        .into_iter()
        .filter(|tok| !FTS_STOPWORDS_ES.contains(tok))
        .collect();

    if meaningful.is_empty() {
        return None;
    }

    Some(
        meaningful
            .into_iter()
            .map(|tok| format!("{tok}*"))
            .collect::<Vec<_>>()
            .join(" OR "),
    )
}

fn register_vector_functions(conn: &Connection) -> Result<(), DbError> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;

    conn.create_scalar_function("vec_cosine_similarity", 2, flags, |ctx| {
        let a = ctx.get_raw(0).as_blob().unwrap_or(&[]);
        let b = ctx.get_raw(1).as_blob().unwrap_or(&[]);
        Ok(blob_cosine_similarity(a, b).unwrap_or(0.0))
    })?;

    conn.create_scalar_function("vec_distance_cosine", 2, flags, |ctx| {
        let a = ctx.get_raw(0).as_blob().unwrap_or(&[]);
        let b = ctx.get_raw(1).as_blob().unwrap_or(&[]);
        let sim = blob_cosine_similarity(a, b).unwrap_or(0.0);
        Ok(1.0 - sim)
    })?;

    Ok(())
}

fn current_unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(0))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_doc(title: &str, note: Option<&str>, ingredient_text: &str) -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: title.to_string(),
            author_note: note.map(ToOwned::to_owned),
            servings_base: 4,
            prep_minutes: 15,
            cook_minutes: 30,
            difficulty: Difficulty::Medium,
            category: DishCategory::Main,
            flavors: FlavorProfile {
                sweet: 1,
                salty: 3,
                sour: 1,
                bitter: 0,
                umami: 4,
                spicy: 1,
            },
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: ingredient_text.to_string(),
                canonical_food_id: Some("aove".to_string()),
                quantity_value: Some(2.0),
                quantity_unit: Some("cucharada".to_string()),
                normalized_grams: Some(27.3),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Sofreír a fuego lento durante 15 minutos.".to_string(),
                timer_seconds: Some(900),
                temperature_celsius: None,
            }],
        }
    }

    #[test]
    fn transactional_roundtrip_and_virtual_total_minutes() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        let doc = sample_doc(
            "Albóndigas en salsa de azafrán",
            Some("Receta manuscrita de la abuela María"),
            "2 cucharadas de AOVE y una pizca de azafrán",
        );
        let recipe_id = doc.id.clone();

        let mut input = SaveRecipeInput::from_doc(doc);
        input.source_type = SourceType::OcrPhoto;
        input.family_rating = Some(5);
        input.dietary_flags = vec!["lactose_free".to_string()];

        let saved = db.save_recipe(&input).expect("save recipe");
        assert_eq!(saved.total_minutes, 45);

        let loaded = db
            .get_recipe(&recipe_id)
            .expect("query ok")
            .expect("recipe exists");
        assert_eq!(loaded.doc.title, "Albóndigas en salsa de azafrán");
        assert_eq!(loaded.total_minutes, 45);
        assert_eq!(loaded.family_rating, Some(5));
        assert_eq!(loaded.doc.ingredients.len(), 1);
        assert_eq!(loaded.doc.steps.len(), 1);
    }

    #[test]
    fn list_and_search_tolerate_legacy_total_minutes_overflow() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        let good = sample_doc("Caldo de verduras", None, "2 l de agua");
        let good_id = good.id.clone();
        db.save_recipe(&SaveRecipeInput::from_doc(good))
            .expect("save good recipe");
        let legacy = sample_doc("Fabada de la tía", None, "500 g de fabes");
        let legacy_id = legacy.id.clone();
        db.save_recipe(&SaveRecipeInput::from_doc(legacy))
            .expect("save legacy recipe");

        // `save_recipe` ya rechaza estos valores: la fila simula una base anterior al límite.
        db.conn
            .execute(
                "UPDATE recipes SET prep_minutes = 40000, cook_minutes = 40000 WHERE id = ?1",
                params![legacy_id],
            )
            .expect("write legacy row");

        let listed = db.list_active_recipes().expect("list with legacy row");
        assert_eq!(listed.len(), 2);

        let loaded = db
            .get_recipe(&legacy_id)
            .expect("query ok")
            .expect("legacy recipe exists");
        assert_eq!(loaded.total_minutes, MAX_TOTAL_MINUTES);
        assert_eq!(loaded.doc.prep_minutes, 25_535);
        assert_eq!(loaded.doc.cook_minutes, 40_000);
        assert_eq!(loaded.doc.validate(), Ok(()));
        // El documento cargado se puede volver a guardar.
        db.save_recipe(&SaveRecipeInput::from_doc(loaded.doc))
            .expect("save loaded legacy recipe");

        db.conn
            .execute(
                "UPDATE recipes SET prep_minutes = 40000, cook_minutes = 40000 WHERE id = ?1",
                params![legacy_id],
            )
            .expect("write legacy row again");
        let hits = db.search_recipes_fts("fabada", 10).expect("fts query");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].total_minutes, MAX_TOTAL_MINUTES);
        assert!(db.get_recipe(&good_id).expect("query ok").is_some());
    }

    #[test]
    fn saving_a_recipe_with_total_minutes_overflow_is_rejected() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        db.save_recipe(&SaveRecipeInput::from_doc(sample_doc(
            "Caldo de verduras",
            None,
            "2 l de agua",
        )))
        .expect("save good recipe");

        let mut too_long = sample_doc("Fabada de la tía", None, "500 g de fabes");
        too_long.prep_minutes = 40_000;
        too_long.cook_minutes = 40_000;
        let mut shared = SaveRecipeInput::from_doc(too_long.clone());
        shared.source_type = SourceType::Shared;
        assert!(matches!(
            db.import_shared_recipe(&shared, None),
            Err(DbError::Domain(DomainError::TotalMinutesOutOfRange { .. }))
        ));
        assert!(matches!(
            db.save_recipe(&SaveRecipeInput::from_doc(too_long)),
            Err(DbError::Domain(DomainError::TotalMinutesOutOfRange { .. }))
        ));
        assert_eq!(db.list_active_recipes().expect("list").len(), 1);
    }

    #[test]
    fn fts5_search_is_accent_and_punctuation_insensitive() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        let doc1 = sample_doc(
            "Albóndigas ibéricas con pimentón de la Vera",
            Some("El toque de la abuela"),
            "500 g de carne picada, 1 cdta de pimentón dulce",
        );
        let doc2 = sample_doc(
            "Crema fría de melón con jamón",
            None,
            "1 kg de melón maduro y virutas de jamón serrano",
        );

        db.save_recipe(&SaveRecipeInput::from_doc(doc1))
            .expect("save 1");
        db.save_recipe(&SaveRecipeInput::from_doc(doc2))
            .expect("save 2");

        // Búsqueda sin tildes encuentra texto con tildes
        let hits = db
            .search_recipes_fts("albondigas con pimenton?!", 10)
            .expect("fts query");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].title.contains("Albóndigas"));

        // Búsqueda con tildes y preposiciones encuentra la receta
        let hits_melon = db
            .search_recipes_fts("crema de melon", 10)
            .expect("fts melon");
        assert_eq!(hits_melon.len(), 1);
        assert!(hits_melon[0].title.contains("melón"));
    }

    #[test]
    fn soft_delete_removes_from_active_and_fts() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        let doc = sample_doc("Guiso de patatas", None, "4 patatas");
        let id = doc.id.clone();
        db.save_recipe(&SaveRecipeInput::from_doc(doc))
            .expect("save");

        assert!(db
            .soft_delete_recipe(&id, Some(1_700_000_000))
            .expect("del"));
        assert!(db.get_recipe(&id).expect("get").is_none());
        assert!(db
            .search_recipes_fts("patatas", 10)
            .expect("fts")
            .is_empty());
    }

    #[test]
    fn legacy_food_catalog_migration_adds_provenance_columns_preserving_rows() {
        let tmp_path =
            std::env::temp_dir().join(format!("legacy_food_cat_{}.sqlite", new_uuid_v7()));
        {
            // Crear una tabla legacy sin las columnas `source` ni `source_ref`
            let raw_conn = Connection::open(&tmp_path).expect("open legacy");
            raw_conn
                .execute_batch(
                    "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);
                     INSERT INTO schema_migrations (version, applied_at) VALUES (1, 1700000000), (2, 1700000001), (3, 1700000002);
                     CREATE TABLE food_catalog (
                         food_id TEXT PRIMARY KEY,
                         name_es TEXT NOT NULL,
                         aliases_es TEXT NOT NULL,
                         density_g_per_ml REAL DEFAULT 1.0,
                         avg_unit_weight_g REAL,
                         culinary_role TEXT NOT NULL,
                         flavor_contribution_json TEXT NOT NULL,
                         kcal_100g REAL NOT NULL,
                         protein_g REAL NOT NULL,
                         carbs_g REAL NOT NULL,
                         sugars_g REAL NOT NULL,
                         fat_g REAL NOT NULL,
                         saturated_fat_g REAL NOT NULL,
                         fiber_g REAL NOT NULL,
                         sodium_mg REAL NOT NULL,
                         allergens_json TEXT NOT NULL
                     );
                     INSERT INTO food_catalog VALUES (
                         'aove', 'Aceite de oliva virgen extra', 'AOVE', 0.91, NULL, 'fat',
                         '{\"sweet\":0,\"salty\":0,\"sour\":0,\"bitter\":1.5,\"umami\":0.5,\"spicy\":0.5}',
                         884.0, 0.0, 0.0, 0.0, 100.0, 14.0, 0.0, 2.0, '[]'
                     );",
                )
                .expect("seed legacy row");
        }

        let db = Database::open(&tmp_path).expect("migrate legacy db");
        let existing = db
            .get_food_by_id("aove")
            .expect("query migrated row")
            .expect("row preserved");
        assert_eq!(existing.name_es, "Aceite de oliva virgen extra");
        assert_eq!(existing.kcal_100g, 884.0);
        assert_eq!(existing.source, "");
        assert_eq!(existing.source_ref, "");

        let _ = std::fs::remove_file(&tmp_path);
    }

    #[test]
    fn open_rejects_database_with_newer_schema_version() {
        let dir = std::env::temp_dir().join(format!("cry24-too-new-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("recetario.sqlite");
        let supported = MIGRATIONS.iter().map(|(v, _)| *v).max().unwrap_or(0);
        {
            let db = Database::open(&path).expect("open initial");
            db.connection()
                .execute_batch(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (99, 0);",
                )
                .expect("insert version 99");
        }

        let err = Database::open(&path).err().expect("must reject version 99");
        assert_eq!(
            err,
            DbError::SchemaTooNew {
                found: 99,
                supported,
            }
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_accepts_database_at_current_schema_version() {
        let dir = std::env::temp_dir().join(format!("cry24-current-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("recetario.sqlite");
        let supported = MIGRATIONS.iter().map(|(v, _)| *v).max().unwrap_or(0);

        let initial_rows: Vec<(i32, i64)> = {
            let db = Database::open(&path).expect("open initial");
            let mut stmt = db
                .connection()
                .prepare("SELECT version, applied_at FROM schema_migrations ORDER BY version ASC")
                .expect("prepare");
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .expect("query")
                .collect::<Result<Vec<_>, _>>()
                .expect("collect")
        };
        assert_eq!(
            initial_rows.last().map(|(v, _)| *v),
            Some(supported),
            "la base inicial debe quedar en la última migración conocida"
        );

        let reopened = Database::open(&path).expect("reopen at current schema version");
        let reopened_rows: Vec<(i32, i64)> = {
            let mut stmt = reopened
                .connection()
                .prepare("SELECT version, applied_at FROM schema_migrations ORDER BY version ASC")
                .expect("prepare");
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .expect("query")
                .collect::<Result<Vec<_>, _>>()
                .expect("collect")
        };
        assert_eq!(reopened_rows, initial_rows);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fts_queries_share_bm25_weights() {
        let mut db = Database::open_in_memory().expect("in-memory db");

        let r1 = sample_doc(
            "Arroz caldoso marinero",
            Some("Servir muy caliente"),
            "300 g de grano bomba y caldo de pescado",
        );
        let r2 = sample_doc(
            "Paella de la huerta",
            Some("Receta tradicional"),
            "300 g de arroz bomba y arroz integral mezclado con arroz verde",
        );
        let r3 = sample_doc(
            "Risotto de boletus",
            Some("Mantecar al final"),
            "250 g de arroz arborio y setas",
        );
        let r4 = sample_doc(
            "Pollo guisado de la abuela",
            Some("Ideal para acompañar con arroz blanco"),
            "800 g de contramuslos de pollo",
        );
        let r5_doc = sample_doc(
            "Sopa verde de verduras",
            Some("Plato ligero de invierno"),
            "2 puerros y 1 zanahoria",
        );
        let mut r5_input = SaveRecipeInput::from_doc(r5_doc.clone());
        r5_input.tags = vec!["arroz".to_string(), "cuchara".to_string()];

        for input in [
            SaveRecipeInput::from_doc(r1),
            SaveRecipeInput::from_doc(r2),
            SaveRecipeInput::from_doc(r3),
            SaveRecipeInput::from_doc(r4),
            r5_input,
        ] {
            db.save_recipe(&input).expect("save recipe");
        }

        let fts_hits = db.search_recipes_fts("arroz", 10).expect("fts search");
        let (_, hybrid_hits) = db
            .search_recipes_hybrid_rrf("arroz", None, 10)
            .expect("hybrid lexical search");

        assert_eq!(fts_hits.len(), 5);
        let fts_ids: Vec<&str> = fts_hits.iter().map(|h| h.recipe_id.as_str()).collect();
        let hybrid_ids: Vec<&str> = hybrid_hits.iter().map(|h| h.recipe_id.as_str()).collect();
        assert_eq!(fts_ids, hybrid_ids);
    }

    #[test]
    fn app_settings_persists_across_reopen() {
        let dir = std::env::temp_dir().join(format!("app-settings-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("recetario.sqlite");

        {
            let mut db = Database::open(&path).expect("open db");
            assert_eq!(db.get_app_setting("last_backup_iso").expect("get"), None);
            db.set_app_setting("last_backup_iso", "2025-02-10T12:34:56Z")
                .expect("set");
            assert_eq!(
                db.get_app_setting("last_backup_iso")
                    .expect("get after set"),
                Some("2025-02-10T12:34:56Z".to_string())
            );
            db.set_app_setting("last_backup_iso", "2025-02-11T08:00:00Z")
                .expect("overwrite");
        }

        let reopened = Database::open(&path).expect("reopen db");
        assert_eq!(
            reopened
                .get_app_setting("last_backup_iso")
                .expect("get reopened"),
            Some("2025-02-11T08:00:00Z".to_string())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_recipe_archives_previous_version() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        let original = sample_doc(
            "Lentejas originales",
            Some("Nota inicial"),
            "300 g de lentejas",
        );
        db.save_recipe(&SaveRecipeInput::from_doc(original.clone()))
            .expect("save initial");

        // Un documento inválido debe ser rechazado sin modificar nada ni archivar historial.
        let mut invalid = original.clone();
        invalid.title.clear();
        assert!(db
            .update_recipe(&SaveRecipeInput::from_doc(invalid))
            .is_err());
        assert_eq!(
            db.get_recipe(&original.id)
                .expect("get")
                .expect("exists")
                .doc
                .title,
            "Lentejas originales"
        );
        assert!(db
            .list_recipe_history(&original.id)
            .expect("history")
            .is_empty());

        let mut edited = original.clone();
        edited.title = "Lentejas mejoradas".to_string();
        edited.ingredients[0].display_text = "350 g de lentejas pardinas".to_string();
        let updated = db
            .update_recipe(&SaveRecipeInput::from_doc(edited.clone()))
            .expect("update valid");
        assert_eq!(updated.doc.title, "Lentejas mejoradas");
        assert_eq!(
            updated.doc.ingredients[0].display_text,
            "350 g de lentejas pardinas"
        );

        let history = db.list_recipe_history(&original.id).expect("history");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].doc.title, "Lentejas originales");
        assert_eq!(
            history[0].doc.ingredients[0].display_text,
            "300 g de lentejas"
        );
    }

    #[test]
    fn delete_recipe_removes_it_from_list_and_search() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        let doc = sample_doc("Gazpacho borrable", None, "1 kg de tomate");
        let vec = [0.25_f32; VECTOR_DIMS];
        db.save_recipe_with_embedding(&SaveRecipeInput::from_doc(doc.clone()), &vec)
            .expect("save with embedding");

        assert_eq!(db.list_active_recipes().expect("list").len(), 1);
        assert_eq!(db.search_recipes_fts("gazpacho", 10).expect("fts").len(), 1);

        assert!(db.soft_delete_recipe(&doc.id, None).expect("soft delete"));
        assert!(db.list_active_recipes().expect("list empty").is_empty());
        assert!(db
            .search_recipes_fts("gazpacho", 10)
            .expect("fts empty")
            .is_empty());
        let (_, hybrid_hits) = db
            .search_recipes_hybrid_rrf("gazpacho", Some(&vec), 10)
            .expect("hybrid empty");
        assert!(hybrid_hits.is_empty());
        assert!(db
            .get_recipe_embedding(&doc.id)
            .expect("embedding query")
            .is_none());
    }

    #[test]
    fn rating_and_cooked_counter_are_persisted() {
        let mut db = Database::open_in_memory().expect("in-memory db");
        let doc = sample_doc("Arroz al horno", None, "300 g de arroz");
        db.save_recipe(&SaveRecipeInput::from_doc(doc.clone()))
            .expect("save");

        assert!(matches!(
            db.set_family_rating(&doc.id, Some(0)),
            Err(DbError::InvalidRating(0))
        ));
        assert!(matches!(
            db.set_family_rating(&doc.id, Some(6)),
            Err(DbError::InvalidRating(6))
        ));

        let rated = db
            .set_family_rating(&doc.id, Some(5))
            .expect("set rating 5");
        assert_eq!(rated.family_rating, Some(5));

        db.increment_times_cooked(&doc.id).expect("cook 1");
        let cooked = db.increment_times_cooked(&doc.id).expect("cook 2");
        assert_eq!(cooked.times_cooked, 2);
        assert_eq!(cooked.family_rating, Some(5));

        let reloaded = db.get_recipe(&doc.id).expect("get").expect("exists");
        assert_eq!(reloaded.family_rating, Some(5));
        assert_eq!(reloaded.times_cooked, 2);
    }
}
