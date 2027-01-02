//! Dictado de recetas por voz: ordena el texto que entrega el reconocedor del móvil y guarda el
//! borrador para no perder lo dicho (`SPEC.md` §6.6). El audio no llega aquí.

use recetario_domain::{
    DictationReviewMark, DictationSection, DictationSegment, ExtractionEngine, SourceType,
    DEFAULT_DICTATION_LOCALE,
};
use recetario_heuristic_nlp::{
    arrange_dictation, build_written_recipe, review_marks, tidy_dictation, ArrangedDictation,
    TidyDictation, WrittenRecipe,
};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::spaces::card_with_spaces;
use crate::{
    enqueue_sync_for_active_browsers, index_recipe_embedding, prepare_save_input, CoreInner,
    RecipeCardDto, TauriBoundaryError, TauriCoreState,
};
use recetario_db::PendingSyncOp;

/// Receta que se quedó a medias, ya ordenada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictationDraftDto {
    pub fields: WrittenRecipe,
    /// Personas, si se dijo para cuántas es.
    pub servings: Option<u8>,
    /// Todo lo dicho, sin ordenar.
    pub said: String,
}

fn db_error(error: recetario_db::DbError) -> TauriBoundaryError {
    TauriBoundaryError::Db(error.to_string())
}

impl TauriCoreState {
    pub fn tidy_dictation(
        &self,
        section: DictationSection,
        text: &str,
    ) -> Result<TidyDictation, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        Ok(tidy_dictation(section, text, &guard.catalog_index))
    }

    pub fn arrange_dictation(&self, text: &str) -> Result<ArrangedDictation, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        Ok(arrange_dictation(text, &guard.catalog_index))
    }

    pub fn dictation_marks(
        &self,
        fields: &WrittenRecipe,
        servings_said: bool,
    ) -> Result<Vec<DictationReviewMark>, TauriBoundaryError> {
        // Con la aplicación cerrada no se responde.
        let _open = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        Ok(review_marks(fields, servings_said))
    }

    /// Receta que se quedó a medias, o `None`.
    pub fn dictation_draft(&self) -> Result<Option<DictationDraftDto>, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let Some(draft) = guard.db.load_dictation_draft().map_err(db_error)? else {
            return Ok(None);
        };
        let transcript = draft.transcript;
        let catalog = &guard.catalog_index;
        let free = transcript.section_text(DictationSection::Free);
        let told = if free.is_empty() {
            ArrangedDictation::default()
        } else {
            arrange_dictation(&free, catalog)
        };
        let part = |section| tidy_dictation(section, &transcript.section_text(section), catalog);
        let (title, ingredients, steps) = (
            part(DictationSection::Title),
            part(DictationSection::Ingredients),
            part(DictationSection::Steps),
        );
        let both = |a: String, b: String| {
            [a, b]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let servings = title.servings.or(ingredients.servings).or(told.servings);
        Ok(Some(DictationDraftDto {
            fields: WrittenRecipe {
                title: if title.text.is_empty() {
                    told.fields.title
                } else {
                    title.text
                },
                servings: servings.unwrap_or(4),
                ingredients: both(told.fields.ingredients, ingredients.text),
                steps: both(told.fields.steps, steps.text),
                note: String::new(),
            },
            servings,
            said: transcript.full_text(),
        }))
    }

    /// Guarda un trozo que el reconocedor ya ha dado por terminado.
    pub fn keep_dictation(
        &self,
        section: DictationSection,
        text: &str,
        confidence: Option<f32>,
    ) -> Result<(), TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard
            .db
            .append_dictation_segment(
                DEFAULT_DICTATION_LOCALE,
                &DictationSegment {
                    section,
                    text: text.to_string(),
                    confidence,
                },
                None,
            )
            .map(|_| ())
            .map_err(db_error)
    }

    /// Borra del borrador una parte, o todo si no se dice cuál.
    pub fn clear_dictation(
        &self,
        section: Option<DictationSection>,
    ) -> Result<(), TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        match section {
            Some(section) => guard.db.clear_dictation_section(section).map(|_| ()),
            None => guard.db.discard_dictation_draft().map(|_| ()),
        }
        .map_err(db_error)
    }

    /// Guarda la receta dictada, ya revisada, y borra el borrador.
    pub fn save_dictated_recipe(
        &self,
        fields: &WrittenRecipe,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref catalog_index,
            ref embedder,
            ref cover_images,
            ref linked_browsers,
            ..
        } = *guard;
        let doc = build_written_recipe(fields, None, catalog_index)
            .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;
        let input = prepare_save_input(
            catalog_index,
            doc,
            SourceType::VoiceDictation,
            ExtractionEngine::RustHeuristic,
        )?;
        let stored = db.save_dictated_recipe(&input).map_err(db_error)?;
        index_recipe_embedding(db, embedder, &stored)?;
        enqueue_sync_for_active_browsers(
            db,
            linked_browsers,
            &stored.doc.id,
            PendingSyncOp::Upsert,
            None,
        )?;
        card_with_spaces(db, stored, cover_images)
    }
}

#[tauri::command]
pub fn cmd_tidy_dictation(
    state: State<'_, TauriCoreState>,
    section: DictationSection,
    text: String,
) -> Result<TidyDictation, TauriBoundaryError> {
    state.tidy_dictation(section, &text)
}

#[tauri::command]
pub fn cmd_arrange_dictation(
    state: State<'_, TauriCoreState>,
    text: String,
) -> Result<ArrangedDictation, TauriBoundaryError> {
    state.arrange_dictation(&text)
}

#[tauri::command]
pub fn cmd_dictation_marks(
    state: State<'_, TauriCoreState>,
    fields: WrittenRecipe,
    servings_said: bool,
) -> Result<Vec<DictationReviewMark>, TauriBoundaryError> {
    state.dictation_marks(&fields, servings_said)
}

#[tauri::command]
pub fn cmd_dictation_draft(
    state: State<'_, TauriCoreState>,
) -> Result<Option<DictationDraftDto>, TauriBoundaryError> {
    state.dictation_draft()
}

#[tauri::command]
pub fn cmd_keep_dictation(
    state: State<'_, TauriCoreState>,
    section: DictationSection,
    text: String,
    confidence: Option<f32>,
) -> Result<(), TauriBoundaryError> {
    state.keep_dictation(section, &text, confidence)
}

#[tauri::command]
pub fn cmd_clear_dictation(
    state: State<'_, TauriCoreState>,
    section: Option<DictationSection>,
) -> Result<(), TauriBoundaryError> {
    state.clear_dictation(section)
}

#[tauri::command]
pub async fn cmd_save_dictated_recipe(
    state: State<'_, TauriCoreState>,
    fields: WrittenRecipe,
) -> Result<RecipeCardDto, TauriBoundaryError> {
    let card = state.save_dictated_recipe(&fields)?;
    let _ = state
        .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
        .await;
    Ok(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_left_half_way_comes_back_tidy_and_is_saved_once() {
        let state = TauriCoreState::new_in_memory_seeded().expect("estado");
        assert_eq!(state.dictation_draft().expect("borrador"), None);
        for (section, text) in [
            (DictationSection::Title, "se llama lentejas de mamá"),
            (
                DictationSection::Ingredients,
                "trescientos gramos de lentejas para seis personas",
            ),
            (DictationSection::Ingredients, "y dos zanahorias"),
            (DictationSection::Steps, "lo cueces todo cuarenta minutos"),
        ] {
            state.keep_dictation(section, text, None).expect("guardar");
        }

        let draft = state.dictation_draft().expect("borrador").expect("hay");
        assert_eq!(draft.fields.title, "Lentejas de mamá");
        assert_eq!(draft.servings, Some(6));
        assert_eq!(
            draft.fields.ingredients,
            "300 gramos de lentejas\n2 zanahorias"
        );
        assert!(draft.said.contains("y dos zanahorias"));

        let before = state.list_recipes().expect("lista").len();
        let card = state.save_dictated_recipe(&draft.fields).expect("receta");
        assert_eq!(card.doc.servings_base, 6);
        assert_eq!(card.doc.ingredients.len(), 2);
        assert_eq!(state.list_recipes().expect("lista").len(), before + 1);
        assert_eq!(state.dictation_draft().expect("borrador"), None);
    }

    #[test]
    fn repeating_or_discarding_forgets_what_was_said() {
        let state = TauriCoreState::new_in_memory_seeded().expect("estado");
        state
            .keep_dictation(
                DictationSection::Free,
                "flan lleva cuatro huevos y medio litro de leche se bate todo",
                Some(0.8),
            )
            .expect("guardar");
        let draft = state.dictation_draft().expect("borrador").expect("hay");
        assert_eq!(draft.fields.title, "Flan");
        assert_eq!(draft.fields.steps, "Se bate todo");
        state
            .clear_dictation(Some(DictationSection::Title))
            .expect("parte");
        assert!(state.dictation_draft().expect("borrador").is_some());
        state.clear_dictation(None).expect("todo");
        assert_eq!(state.dictation_draft().expect("borrador"), None);
    }
}
