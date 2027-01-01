//! Borrador del dictado de recetas por voz (`SPEC.md` §6.6, punto 7).
//!
//! Cada tramo que el motor de voz da por terminado se guarda al momento, para que una llamada,
//! un silencio largo o el cierre de la app no obliguen a repetir lo dictado. El borrador se borra
//! al guardar la receta o al descartarlo.

use std::str::FromStr;

use recetario_domain::{DictationSection, DictationSegment, DictationTranscript};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{current_unix_timestamp, Database, DbError, SaveRecipeInput, StoredRecipe};

/// Dictado a medias recuperado de SQLite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationDraft {
    pub transcript: DictationTranscript,
    /// Momento en que se guardó el último tramo.
    pub updated_at_unix: i64,
}

impl Database {
    /// Añade al borrador un tramo terminado. Un tramo sin texto no se guarda.
    ///
    /// Devuelve el número de tramos que tiene el borrador después de añadirlo.
    pub fn append_dictation_segment(
        &mut self,
        locale: &str,
        segment: &DictationSegment,
        now_unix: Option<i64>,
    ) -> Result<usize, DbError> {
        let text = segment.text.trim();
        if !text.is_empty() {
            self.conn.execute(
                "INSERT INTO dictation_draft_segments (locale, section, text, confidence, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    locale,
                    segment.section.as_str(),
                    text,
                    segment.confidence.map(f64::from),
                    now_unix.unwrap_or_else(current_unix_timestamp),
                ],
            )?;
        }
        self.count_dictation_segments()
    }

    /// Borrador actual, o `None` si no hay nada dictado a medias.
    pub fn load_dictation_draft(&self) -> Result<Option<DictationDraft>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT locale, section, text, confidence, created_at
             FROM dictation_draft_segments ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<f64>>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?;

        let mut locale: Option<String> = None;
        let mut segments = Vec::new();
        let mut updated_at_unix = 0_i64;
        for row in rows {
            let (row_locale, section, text, confidence, created_at) = row?;
            // El idioma del borrador es el del último tramo dictado.
            locale = Some(row_locale);
            updated_at_unix = updated_at_unix.max(created_at);
            segments.push(DictationSegment {
                section: DictationSection::from_str(&section)?,
                text,
                // La confianza se guarda como REAL (f64) y el dominio la expone como f32.
                confidence: confidence.map(|value| value as f32),
            });
        }

        match locale {
            Some(locale) => Ok(Some(DictationDraft {
                transcript: DictationTranscript { locale, segments },
                updated_at_unix,
            })),
            None => Ok(None),
        }
    }

    /// Quita del borrador los tramos de una sección (acción «Repetir»). Devuelve cuántos quitó.
    pub fn clear_dictation_section(&mut self, section: DictationSection) -> Result<usize, DbError> {
        let removed = self.conn.execute(
            "DELETE FROM dictation_draft_segments WHERE section = ?1",
            params![section.as_str()],
        )?;
        Ok(removed)
    }

    /// Borra el borrador completo. Devuelve `true` si había algo que borrar.
    pub fn discard_dictation_draft(&mut self) -> Result<bool, DbError> {
        let removed = self
            .conn
            .execute("DELETE FROM dictation_draft_segments", [])?;
        Ok(removed > 0)
    }

    /// Guarda la receta dictada y borra el borrador en la misma transacción: o quedan las dos
    /// cosas hechas o ninguna, de modo que un fallo al guardar no pierde lo dictado.
    pub fn save_dictated_recipe(
        &mut self,
        input: &SaveRecipeInput,
    ) -> Result<StoredRecipe, DbError> {
        let tx = self.conn.transaction()?;
        let stored = Self::save_recipe_in_tx(&tx, input)?;
        tx.execute("DELETE FROM dictation_draft_segments", [])?;
        tx.commit()?;
        Ok(stored)
    }

    fn count_dictation_segments(&self) -> Result<usize, DbError> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM dictation_draft_segments", [], |row| {
                    row.get(0)
                })?;
        usize::try_from(count).map_err(|e| DbError::NumericConversion {
            column: "dictation_draft_segments.count".to_string(),
            detail: e.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use recetario_domain::{
        new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1,
        ScalingMode, SourceType, StepItem, RECIPE_SCHEMA_VERSION_V1,
    };

    use super::*;

    fn segment(section: DictationSection, text: &str, confidence: Option<f32>) -> DictationSegment {
        DictationSegment {
            section,
            text: text.to_string(),
            confidence,
        }
    }

    fn dictated_doc() -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: RECIPE_SCHEMA_VERSION_V1,
            id: new_uuid_v7(),
            title: "Tortilla de patatas".to_string(),
            author_note: None,
            servings_base: 4,
            prep_minutes: 15,
            cook_minutes: 20,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile::default(),
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: "6 huevos".to_string(),
                canonical_food_id: None,
                quantity_value: Some(6.0),
                quantity_unit: None,
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Batir los huevos y cuajar la tortilla.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        }
    }

    #[test]
    fn draft_survives_closing_the_database_and_keeps_the_spoken_order() {
        let dir = std::env::temp_dir().join(format!("cocinametu-dictation-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("recetario.sqlite3");

        {
            let mut db = Database::open(&path).expect("open");
            assert_eq!(db.load_dictation_draft().expect("load"), None);
            let n = db
                .append_dictation_segment(
                    "es-ES",
                    &segment(DictationSection::Title, "tortilla de patatas", Some(0.92)),
                    Some(1_000),
                )
                .expect("append title");
            assert_eq!(n, 1);
            db.append_dictation_segment(
                "es-ES",
                &segment(DictationSection::Ingredients, "seis huevos", None),
                Some(1_010),
            )
            .expect("append ing 1");
            // Un tramo en blanco no se guarda.
            let n = db
                .append_dictation_segment(
                    "es-ES",
                    &segment(DictationSection::Ingredients, "   ", None),
                    Some(1_015),
                )
                .expect("append blank");
            assert_eq!(n, 2);
            db.append_dictation_segment(
                "es-ES",
                &segment(DictationSection::Ingredients, "un kilo de patatas", None),
                Some(1_020),
            )
            .expect("append ing 2");
            // La app se cierra aquí: la conexión se suelta sin guardar la receta.
        }

        let db = Database::open(&path).expect("reopen");
        let draft = db.load_dictation_draft().expect("load").expect("draft");
        assert_eq!(draft.updated_at_unix, 1_020);
        assert_eq!(draft.transcript.locale, "es-ES");
        assert_eq!(
            draft
                .transcript
                .segments
                .iter()
                .map(|s| (s.section, s.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (DictationSection::Title, "tortilla de patatas"),
                (DictationSection::Ingredients, "seis huevos"),
                (DictationSection::Ingredients, "un kilo de patatas"),
            ]
        );
        let confidence = draft.transcript.segments[0].confidence.expect("confidence");
        assert!((confidence - 0.92).abs() < 1e-6);
        assert_eq!(draft.transcript.segments[1].confidence, None);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn repeating_a_question_clears_only_that_section() {
        let mut db = Database::open_in_memory().expect("db");
        for (section, text) in [
            (DictationSection::Title, "lentejas"),
            (DictationSection::Ingredients, "medio kilo de lentejas"),
            (DictationSection::Ingredients, "un chorizo"),
            (DictationSection::Steps, "se cuece todo una hora"),
        ] {
            db.append_dictation_segment("es-ES", &segment(section, text, None), None)
                .expect("append");
        }

        assert_eq!(
            db.clear_dictation_section(DictationSection::Ingredients)
                .expect("clear"),
            2
        );
        let draft = db.load_dictation_draft().expect("load").expect("draft");
        assert_eq!(
            draft.transcript.full_text(),
            "lentejas se cuece todo una hora"
        );

        assert!(db.discard_dictation_draft().expect("discard"));
        assert_eq!(db.load_dictation_draft().expect("load"), None);
        assert!(!db.discard_dictation_draft().expect("discard again"));
    }

    #[test]
    fn saving_the_dictated_recipe_removes_the_draft_and_a_failed_save_keeps_it() {
        let mut db = Database::open_in_memory().expect("db");
        db.append_dictation_segment(
            "es-ES",
            &segment(
                DictationSection::Free,
                "tortilla de patatas con seis huevos",
                None,
            ),
            None,
        )
        .expect("append");

        // Una receta que no pasa la validación no se guarda y el borrador sigue ahí.
        let mut invalid = SaveRecipeInput::from_doc(dictated_doc());
        invalid.doc.title = String::new();
        assert!(db.save_dictated_recipe(&invalid).is_err());
        assert!(db.load_dictation_draft().expect("load").is_some());

        let mut input = SaveRecipeInput::from_doc(dictated_doc());
        input.source_type = SourceType::VoiceDictation;
        let stored = db.save_dictated_recipe(&input).expect("save");
        assert_eq!(stored.source_type, SourceType::VoiceDictation);
        assert_eq!(db.load_dictation_draft().expect("load"), None);

        let reloaded = db.get_recipe(&stored.doc.id).expect("get").expect("recipe");
        assert_eq!(reloaded.source_type, SourceType::VoiceDictation);
    }
}
