use std::str::FromStr;
use std::sync::Arc;

use recetario_domain::{
    BookChapterPlan, BookOutline, CulinarySubstitution, DishCategory, ExtractionEngine,
    LocalAiCapability, LocalAiError, OnDeviceAssistant, RecipeDocV1, SubstitutionGoal,
    MAX_BOOK_OUTLINE_CATALOG_LINES, MAX_LOCAL_AI_OCR_CHARS,
};
use recetario_heuristic_nlp::{parse_ocr_recipe, HeuristicNlpError};
use recetario_importer::clean_raw_ocr_text;
use recetario_nutrition::{
    analyze_recipe_nutrition, enrich_ingredient_with_catalog, suggest_substitutions,
    FoodCatalogIndex, NutritionError, SubstitutionSuggestion,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errores fatales únicamente cuando la entrada en sí está vacía o corrupta más allá de cualquier fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum OrchestratorError {
    #[error("el texto OCR está vacío o es ilegible incluso para el parser heurístico: {0}")]
    HeuristicFallback(#[from] HeuristicNlpError),

    #[error("error en análisis nutricional determinista: {0}")]
    Nutrition(#[from] NutritionError),

    #[error("el catálogo compacto de recetas para el libro está vacío")]
    EmptyBookCatalog,
}

/// Resultado de estructurar una receta mediante cascada IA Local del SO -> Fallback Heurístico en Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrchestratedRecipeResult {
    pub doc: RecipeDocV1,
    pub engine_used: ExtractionEngine,
    /// Si el LLM local falló (`BatteryQuotaExceeded`, `ContextWindowExceeded`, `NotSupported`, etc.)
    /// y la receta fue rescatada por `heuristic-nlp`, queda registrado aquí sin perder datos.
    pub degraded_from_error: Option<LocalAiError>,
}

/// Resultado de generar consejos de mejora culinaria combinando motor experto + redacción local opcional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrchestratedTipsResult {
    pub tips: Vec<String>,
    pub verified_substitutions: Vec<SubstitutionSuggestion>,
    pub polished_by_local_llm: bool,
    pub degraded_from_error: Option<LocalAiError>,
}

/// Resultado de organizar capítulos del libro con validación estricta de IDs y fallback determinista.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestratedBookOutlineResult {
    pub outline: BookOutline,
    pub organized_by_local_llm: bool,
    pub degraded_from_error: Option<LocalAiError>,
}

/// Orquestador local en cascada (`SPEC.md` §5.2, §6.1, §6.2 y §6.5).
/// Intenta emplear el LLM del sistema operativo (`AppleFoundationModels` / `AndroidGeminiNano`) respetando
/// límites de ventana de contexto y cae automáticamente a los motores deterministas en Rust ante cualquier
/// indisponibilidad, exceso de batería o desviación de esquema.
pub struct LocalAiOrchestrator<A: OnDeviceAssistant> {
    assistant: A,
    catalog: Arc<FoodCatalogIndex>,
    substitutions: Arc<Vec<CulinarySubstitution>>,
}

impl<A: OnDeviceAssistant> LocalAiOrchestrator<A> {
    pub fn new(
        assistant: A,
        catalog: Arc<FoodCatalogIndex>,
        substitutions: Arc<Vec<CulinarySubstitution>>,
    ) -> Self {
        Self {
            assistant,
            catalog,
            substitutions,
        }
    }

    pub fn assistant(&self) -> &A {
        &self.assistant
    }

    pub fn capability(&self) -> LocalAiCapability {
        self.assistant.capability()
    }

    /// Estructura texto OCR sucio en un `RecipeDocV1` validado y enriquecido con gramos deterministas.
    /// Garantiza que ningún fallo del LLM móvil (`Unavailable`, `NotSupported`, `BatteryQuotaExceeded`,
    /// `ContextWindowExceeded`, `SchemaValidationFailed`) provoque la pérdida de la receta.
    pub fn structure_ocr_with_fallback(
        &self,
        raw_ocr_text: &str,
    ) -> Result<OrchestratedRecipeResult, OrchestratorError> {
        let clean_text = clean_raw_ocr_text(raw_ocr_text);
        let cap = self.assistant.capability();

        let target_engine = match cap {
            LocalAiCapability::AppleFoundationModels => Some(ExtractionEngine::AppleFm),
            LocalAiCapability::AndroidGeminiNano => Some(ExtractionEngine::GeminiNano),
            LocalAiCapability::Unavailable(_) => None,
        };

        let mut degraded_error: Option<LocalAiError> = None;

        if let Some(engine) = target_engine {
            if clean_text.chars().count() > MAX_LOCAL_AI_OCR_CHARS {
                // Respetar prohibición de SPEC.md §5.2: no enviar > 2.500 caracteres al LLM móvil
                degraded_error = Some(LocalAiError::ContextWindowExceeded);
            } else {
                match self.assistant.structure_ocr_recipe(&clean_text) {
                    Ok(mut draft) => {
                        // Normalizar siempre cantidades/gramos con el catálogo determinista (0 alucinaciones nutricionales)
                        for ing in &mut draft.ingredients {
                            enrich_ingredient_with_catalog(ing, &self.catalog);
                        }
                        match draft.validate() {
                            Ok(()) => {
                                return Ok(OrchestratedRecipeResult {
                                    doc: draft,
                                    engine_used: engine,
                                    degraded_from_error: None,
                                });
                            }
                            Err(dom_err) => {
                                degraded_error =
                                    Some(LocalAiError::SchemaValidationFailed(dom_err.to_string()));
                            }
                        }
                    }
                    Err(ai_err) => {
                        degraded_error = Some(ai_err);
                    }
                }
            }
        }

        // Fallback universal 100 % determinista en Rust (`crates/heuristic-nlp`)
        let doc = parse_ocr_recipe(&clean_text, &self.catalog)?;
        Ok(OrchestratedRecipeResult {
            doc,
            engine_used: ExtractionEngine::RustHeuristic,
            degraded_from_error: degraded_error,
        })
    }

    /// Calcula sustituciones verificadas sobre la receta y opcionalmente las redacta con el LLM local
    /// dentro de un presupuesto compacto, cayendo a las tarjetas técnicas verificadas si falla o no hay NPU.
    pub fn suggest_tips_with_fallback(
        &self,
        recipe: &RecipeDocV1,
        goal: Option<SubstitutionGoal>,
    ) -> Result<OrchestratedTipsResult, OrchestratorError> {
        let report = analyze_recipe_nutrition(recipe, &self.catalog)?;
        let verified =
            suggest_substitutions(recipe, &report, &self.catalog, &self.substitutions, goal);

        let deterministic_cards: Vec<String> = verified
            .iter()
            .map(|s| match s.technique_note_es {
                Some(ref note) => {
                    format!("{} {}. ({note})", s.fact_summary_es, s.replacement_text_es)
                }
                None => format!("{} {}", s.fact_summary_es, s.replacement_text_es),
            })
            .collect();

        if deterministic_cards.is_empty() || !self.assistant.capability().is_available() {
            return Ok(OrchestratedTipsResult {
                tips: deterministic_cards,
                verified_substitutions: verified,
                polished_by_local_llm: false,
                degraded_from_error: None,
            });
        }

        // Limitar el lote enviado al LLM móvil a las 4 reglas de mayor impacto (~300 tokens, SPEC.md §6.2)
        let compact_hints: Vec<String> = deterministic_cards.iter().take(4).cloned().collect();

        match self
            .assistant
            .polish_improvement_tips(recipe, &compact_hints)
        {
            Ok(polished)
                if !polished.is_empty() && polished.iter().all(|t| !t.trim().is_empty()) =>
            {
                Ok(OrchestratedTipsResult {
                    tips: polished,
                    verified_substitutions: verified,
                    polished_by_local_llm: true,
                    degraded_from_error: None,
                })
            }
            Ok(_) => Ok(OrchestratedTipsResult {
                tips: deterministic_cards,
                verified_substitutions: verified,
                polished_by_local_llm: false,
                degraded_from_error: Some(LocalAiError::SchemaValidationFailed(
                    "lista de sugerencias vacía devuelta por LLM local".to_string(),
                )),
            }),
            Err(err) => Ok(OrchestratedTipsResult {
                tips: deterministic_cards,
                verified_substitutions: verified,
                polished_by_local_llm: false,
                degraded_from_error: Some(err),
            }),
        }
    }

    /// Organiza un índice compacto (`"id|título|categoría"`) en capítulos editoriales verificando que no
    /// falte ninguna receta y aplicando agrupación gastronómica determinista en Rust como respaldo.
    pub fn organize_chapters_with_fallback(
        &self,
        compact_catalog: &str,
        user_theme: &str,
    ) -> Result<OrchestratedBookOutlineResult, OrchestratorError> {
        let entries = parse_compact_catalog_lines(compact_catalog);
        if entries.is_empty() {
            return Err(OrchestratorError::EmptyBookCatalog);
        }
        let expected_ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();

        let mut degraded_error: Option<LocalAiError> = None;

        if self.assistant.capability().is_available() {
            if entries.len() > MAX_BOOK_OUTLINE_CATALOG_LINES {
                degraded_error = Some(LocalAiError::ContextWindowExceeded);
            } else {
                match self
                    .assistant
                    .organize_book_chapters(compact_catalog, user_theme)
                {
                    Ok(outline) => match outline.validate_against_ids(&expected_ids) {
                        Ok(()) => {
                            return Ok(OrchestratedBookOutlineResult {
                                outline,
                                organized_by_local_llm: true,
                                degraded_from_error: None,
                            });
                        }
                        Err(val_err) => {
                            degraded_error = Some(val_err);
                        }
                    },
                    Err(ai_err) => {
                        degraded_error = Some(ai_err);
                    }
                }
            }
        }

        let fallback_outline = organize_chapters_deterministically(&entries, user_theme);
        Ok(OrchestratedBookOutlineResult {
            outline: fallback_outline,
            organized_by_local_llm: false,
            degraded_from_error: degraded_error,
        })
    }
}

struct CompactCatalogEntry {
    id: String,
    category: DishCategory,
}

fn parse_compact_catalog_lines(compact_catalog: &str) -> Vec<CompactCatalogEntry> {
    let mut out = Vec::new();
    for raw_line in compact_catalog.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(3, '|');
        let id = parts.next().map(str::trim).unwrap_or("");
        if id.is_empty() {
            continue;
        }
        let _title = parts.next().unwrap_or("");
        let cat_raw = parts.next().map(str::trim).unwrap_or("main");
        let category = DishCategory::from_str(cat_raw).unwrap_or(DishCategory::Main);
        out.push(CompactCatalogEntry {
            id: id.to_string(),
            category,
        });
    }
    out
}

fn organize_chapters_deterministically(
    entries: &[CompactCatalogEntry],
    user_theme: &str,
) -> BookOutline {
    let chapter_order: &[(DishCategory, &str, &str)] = &[
        (
            DishCategory::Starter,
            "Para abrir boca",
            "Entrantes, tapas y picoteo de la mesa familiar",
        ),
        (
            DishCategory::Soup,
            "Cuchara y puchero",
            "Sopas, cremas y caldos reconfortantes",
        ),
        (
            DishCategory::Main,
            "Platos principales de casa",
            "Guisos, arroces, carnes y pescados de diario y domingo",
        ),
        (
            DishCategory::Sauce,
            "Salsas y bases de cocina",
            "Aderezos, emulsiones y sofritos esenciales",
        ),
        (
            DishCategory::Dessert,
            "Dulces y sobremesa",
            "Repostería casera y postres de tradición",
        ),
        (
            DishCategory::Drink,
            "Bebidas y refrescos",
            "Jarras y preparaciones para brindar",
        ),
    ];

    let mut chapters = Vec::new();
    for (cat, title, subtitle) in chapter_order {
        let ids: Vec<String> = entries
            .iter()
            .filter(|e| e.category == *cat)
            .map(|e| e.id.clone())
            .collect();
        if !ids.is_empty() {
            chapters.push(BookChapterPlan {
                title: (*title).to_string(),
                subtitle: Some((*subtitle).to_string()),
                recipe_ids: ids,
            });
        }
    }

    let trimmed_theme = user_theme.trim();
    let suggestion = if trimmed_theme.is_empty() {
        Some("Nuestro Recetario Familiar".to_string())
    } else {
        Some(format!("Recetario Familiar: {trimmed_theme}"))
    };

    BookOutline {
        book_title_suggestion: suggestion,
        chapters,
    }
}
