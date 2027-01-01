#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod catalog_data;

pub use catalog_data::{default_culinary_substitutions, default_food_catalog};

#[cfg(feature = "cli")]
mod cli_support {
    use std::fs;
    use std::io::Read;
    use std::path::Path;
    use std::str::FromStr;

    use recetario_db::{Database, DbError};
    use recetario_domain::{
        CulinaryRole, CulinarySubstitution, DomainError, FlavorWeights, FoodCatalogEntry,
        SubstitutionGoal,
    };
    use serde::{Deserialize, Serialize};
    use thiserror::Error;

    use super::{default_culinary_substitutions, default_food_catalog};

    /// Errores tipados del constructor de semilla e importador CSV BEDCA/USDA.
    #[derive(Debug, Error)]
    pub enum SeedError {
        #[error("error de base de datos: {0}")]
        Db(#[from] DbError),

        #[error("error de dominio: {0}")]
        Domain(#[from] DomainError),

        #[error("error de E/S: {0}")]
        Io(#[from] std::io::Error),

        #[error("error de lectura CSV: {0}")]
        Csv(#[from] csv::Error),

        #[error("error de formato JSON en columna CSV: {0}")]
        Json(#[from] serde_json::Error),
    }

    /// Resumen de construcción o ampliación de `nutrition_seed.sqlite`.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct SeedBuildReport {
        pub foods_upserted: usize,
        pub substitutions_upserted: usize,
        pub total_foods_in_db: usize,
        pub total_substitutions_in_db: usize,
    }

    /// Fila CSV estándar para importar o ampliar alimentos desde exportaciones BEDCA / USDA.
    ///
    /// Columnas esperadas en la cabecera CSV:
    /// `food_id,name_es,aliases_es,density_g_per_ml,avg_unit_weight_g,culinary_role,sweet,salty,sour,bitter,umami,spicy,kcal_100g,protein_g,carbs_g,sugars_g,fat_g,saturated_fat_g,fiber_g,sodium_mg,allergens`
    /// (`aliases_es` y `allergens` aceptan listas separadas por `|` o `;`).
    #[derive(Debug, Clone, Deserialize)]
    pub struct CsvFoodRow {
        pub food_id: String,
        pub name_es: String,
        #[serde(default)]
        pub aliases_es: String,
        #[serde(default = "default_density")]
        pub density_g_per_ml: f64,
        pub avg_unit_weight_g: Option<f64>,
        pub culinary_role: String,
        #[serde(default)]
        pub sweet: f64,
        #[serde(default)]
        pub salty: f64,
        #[serde(default)]
        pub sour: f64,
        #[serde(default)]
        pub bitter: f64,
        #[serde(default)]
        pub umami: f64,
        #[serde(default)]
        pub spicy: f64,
        pub kcal_100g: f64,
        pub protein_g: f64,
        pub carbs_g: f64,
        pub sugars_g: f64,
        pub fat_g: f64,
        pub saturated_fat_g: f64,
        pub fiber_g: f64,
        pub sodium_mg: f64,
        #[serde(default)]
        pub allergens: String,
        #[serde(default = "default_food_source")]
        pub source: String,
        #[serde(default)]
        pub source_ref: String,
    }

    const fn default_density() -> f64 {
        1.0
    }

    fn default_food_source() -> String {
        "USDA_FDC".to_string()
    }

    impl CsvFoodRow {
        pub fn into_entry(self) -> Result<FoodCatalogEntry, SeedError> {
            let role = CulinaryRole::from_str(&self.culinary_role)?;
            let aliases_es = split_list_field(&self.aliases_es);
            let allergens = split_list_field(&self.allergens);
            Ok(FoodCatalogEntry {
                food_id: self.food_id.trim().to_string(),
                name_es: self.name_es.trim().to_string(),
                aliases_es,
                density_g_per_ml: self.density_g_per_ml,
                avg_unit_weight_g: self.avg_unit_weight_g,
                culinary_role: role,
                flavor_contribution: FlavorWeights {
                    sweet: self.sweet,
                    salty: self.salty,
                    sour: self.sour,
                    bitter: self.bitter,
                    umami: self.umami,
                    spicy: self.spicy,
                },
                kcal_100g: self.kcal_100g,
                protein_g: self.protein_g,
                carbs_g: self.carbs_g,
                sugars_g: self.sugars_g,
                fat_g: self.fat_g,
                saturated_fat_g: self.saturated_fat_g,
                fiber_g: self.fiber_g,
                sodium_mg: self.sodium_mg,
                allergens,
                source: if self.source.trim().is_empty() {
                    "USDA_FDC".to_string()
                } else {
                    self.source.trim().to_string()
                },
                source_ref: if self.source_ref.trim().is_empty() {
                    format!("CSV:{}", self.food_id.trim())
                } else {
                    self.source_ref.trim().to_string()
                },
            })
        }
    }

    /// Fila CSV para importar nuevas reglas en `culinary_substitutions`.
    #[derive(Debug, Clone, Deserialize)]
    pub struct CsvSubstitutionRow {
        pub id: String,
        pub target_goal: String,
        pub from_food_id: Option<String>,
        pub from_culinary_role: Option<String>,
        pub replacement_text_es: String,
        #[serde(default = "default_density")]
        pub gram_ratio: f64,
        pub technique_note_es: Option<String>,
    }

    impl CsvSubstitutionRow {
        pub fn into_substitution(self) -> Result<CulinarySubstitution, SeedError> {
            let target_goal = SubstitutionGoal::from_str(&self.target_goal)?;
            let from_food_id = self
                .from_food_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let from_culinary_role = match self.from_culinary_role {
                Some(ref r) if !r.trim().is_empty() => Some(CulinaryRole::from_str(r)?),
                _ => None,
            };
            let technique_note_es = self
                .technique_note_es
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            Ok(CulinarySubstitution {
                id: self.id.trim().to_string(),
                target_goal,
                from_food_id,
                from_culinary_role,
                replacement_text_es: self.replacement_text_es.trim().to_string(),
                gram_ratio: self.gram_ratio,
                technique_note_es,
            })
        }
    }

    fn split_list_field(raw: &str) -> Vec<String> {
        raw.split(['|', ';'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }

    /// Parsea alimentos desde cualquier lector CSV compatible con BEDCA/USDA normalizado.
    pub fn parse_foods_csv<R: Read>(reader: R) -> Result<Vec<FoodCatalogEntry>, SeedError> {
        let mut csv_reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(reader);
        let mut entries = Vec::new();
        for record in csv_reader.deserialize::<CsvFoodRow>() {
            let row = record?;
            entries.push(row.into_entry()?);
        }
        Ok(entries)
    }

    /// Parsea reglas de sustitución culinaria desde un lector CSV.
    pub fn parse_substitutions_csv<R: Read>(
        reader: R,
    ) -> Result<Vec<CulinarySubstitution>, SeedError> {
        let mut csv_reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(reader);
        let mut subs = Vec::new();
        for record in csv_reader.deserialize::<CsvSubstitutionRow>() {
            let row = record?;
            subs.push(row.into_substitution()?);
        }
        Ok(subs)
    }

    /// Construye (o actualiza) el archivo SQLite semilla con el catálogo base y, opcionalmente,
    /// archivos CSV adicionales de BEDCA/USDA y sustituciones.
    pub fn build_seed_sqlite(
        output_path: impl AsRef<Path>,
        extra_foods_csv: Option<&Path>,
        extra_subs_csv: Option<&Path>,
        overwrite: bool,
    ) -> Result<SeedBuildReport, SeedError> {
        let out = output_path.as_ref();
        if let Some(parent) = out.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        if overwrite && out.exists() {
            fs::remove_file(out)?;
        }

        let mut db = Database::open(out)?;
        // Usar journal_mode DELETE en un archivo semilla estático evita dejar archivos -wal/-shm en assets/
        db.connection()
            .execute_batch("PRAGMA journal_mode = DELETE;")
            .map_err(DbError::from)?;

        let mut foods = default_food_catalog();
        if let Some(csv_path) = extra_foods_csv {
            let file = fs::File::open(csv_path)?;
            let imported = parse_foods_csv(file)?;
            foods.extend(imported);
        }

        let mut subs = default_culinary_substitutions();
        if let Some(csv_path) = extra_subs_csv {
            let file = fs::File::open(csv_path)?;
            let imported = parse_substitutions_csv(file)?;
            subs.extend(imported);
        }

        let foods_upserted = db.upsert_food_catalog(&foods)?;
        let substitutions_upserted = db.upsert_culinary_substitutions(&subs)?;

        db.connection()
            .execute_batch("VACUUM;")
            .map_err(DbError::from)?;

        let total_foods_in_db = db.list_food_catalog()?.len();
        let total_substitutions_in_db = db.list_culinary_substitutions(None)?.len();

        Ok(SeedBuildReport {
            foods_upserted,
            substitutions_upserted,
            total_foods_in_db,
            total_substitutions_in_db,
        })
    }

    /// Siembra una instancia `Database` en memoria con el catálogo y sustituciones por defecto.
    pub fn seed_in_memory_database(db: &mut Database) -> Result<(usize, usize), DbError> {
        let foods = default_food_catalog();
        let subs = default_culinary_substitutions();
        let f_count = db.upsert_food_catalog(&foods)?;
        let s_count = db.upsert_culinary_substitutions(&subs)?;
        Ok((f_count, s_count))
    }
}

#[cfg(feature = "cli")]
pub use cli_support::{
    build_seed_sqlite, parse_foods_csv, parse_substitutions_csv, seed_in_memory_database,
    CsvFoodRow, CsvSubstitutionRow, SeedBuildReport, SeedError,
};

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::SubstitutionGoal;
    use std::collections::HashSet;

    #[test]
    fn default_seed_exceeds_minimum_catalog_and_substitution_counts() {
        let foods = default_food_catalog();
        assert!(
            foods.len() >= 120,
            "se esperaban >= 120 ingredientes, hay {}",
            foods.len()
        );

        let unique_ids: HashSet<&str> = foods.iter().map(|f| f.food_id.as_str()).collect();
        assert_eq!(unique_ids.len(), foods.len(), "food_id duplicado detectado");

        for entry in &foods {
            assert!(entry.density_g_per_ml > 0.1 && entry.density_g_per_ml < 2.5);
            assert!(entry.kcal_100g >= 0.0 && entry.kcal_100g <= 950.0);
            assert!(
                !entry.source.trim().is_empty(),
                "alimento '{}' sin source",
                entry.food_id
            );
            assert!(
                !entry.source_ref.trim().is_empty(),
                "alimento '{}' sin source_ref",
                entry.food_id
            );
        }

        let subs = default_culinary_substitutions();
        assert!(
            subs.len() >= 25,
            "se esperaban >= 25 sustituciones, hay {}",
            subs.len()
        );

        // Verificar que los 5 objetivos están cubiertos
        for goal in [
            SubstitutionGoal::LowerFat,
            SubstitutionGoal::GlutenFree,
            SubstitutionGoal::Vegan,
            SubstitutionGoal::BoostUmami,
            SubstitutionGoal::ReduceSugar,
        ] {
            let count = subs.iter().filter(|s| s.target_goal == goal).count();
            assert!(count >= 5, "objetivo {goal} tiene pocas reglas: {count}");
        }
    }

    #[cfg(feature = "cli")]
    #[test]
    fn csv_importer_parses_bedca_usda_rows_and_upserts() {
        let csv_data = "\
food_id,name_es,aliases_es,density_g_per_ml,avg_unit_weight_g,culinary_role,sweet,salty,sour,bitter,umami,spicy,kcal_100g,protein_g,carbs_g,sugars_g,fat_g,saturated_fat_g,fiber_g,sodium_mg,allergens
gofio_canario,Gofio de millo,gofio|harina tostada de maiz,0.58,,flour,1.2,0.2,0.0,0.3,0.6,0.0,368.0,9.5,75.0,1.5,3.2,0.5,7.2,12.0,
queso_cabrales,Queso de Cabrales,cabrales|queso azul asturiano,0.70,,dairy,0.1,4.2,0.6,0.8,4.8,0.5,390.0,21.0,2.0,0.5,33.0,21.5,0.0,1350.0,milk
";
        let imported = parse_foods_csv(csv_data.as_bytes()).expect("valid csv");
        assert_eq!(imported.len(), 2);
        assert_eq!(imported[0].food_id, "gofio_canario");
        assert_eq!(imported[0].aliases_es.len(), 2);
        assert_eq!(imported[1].allergens, vec!["milk".to_string()]);

        let mut db = recetario_db::Database::open_in_memory().expect("db");
        seed_in_memory_database(&mut db).expect("base seed");
        let base_count = db.list_food_catalog().expect("list").len();
        db.upsert_food_catalog(&imported).expect("upsert csv");
        let after_count = db.list_food_catalog().expect("list").len();
        assert_eq!(after_count, base_count + 2);
    }
}
