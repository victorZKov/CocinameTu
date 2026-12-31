use std::collections::HashMap;

use recetario_domain::{
    normalize_search_text, BookChapterPlan, BookOutline, DishCategory, OnDeviceAssistant,
    RecipeDocV1,
};
use serde::{Deserialize, Serialize};

use crate::dpi::BookPhotoAsset;
use crate::BookEngineError;

/// Límite seguro de títulos por lote enviado al `OnDeviceAssistant` (`<= 50`, dentro del techo de 4.096 tokens de `SPEC.md` §6.5).
pub const SAFE_ASSISTANT_BATCH_RECIPES: usize = 50;

/// Techo máximo de caracteres por lote compacto (`"id|título|categoría"`) para no acercarse a 4.096 tokens móviles.
pub const SAFE_ASSISTANT_BATCH_CHARS: usize = 3_200;

/// Receta enriquecida con señales familiares para el curador local de libros.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuratableRecipe {
    pub doc: RecipeDocV1,
    #[serde(default)]
    pub family_rating: Option<u8>,
    #[serde(default)]
    pub times_cooked: u32,
    #[serde(default)]
    pub family_author: Option<String>,
    #[serde(default)]
    pub cover_photo: Option<BookPhotoAsset>,
}

impl CuratableRecipe {
    pub fn from_doc(doc: RecipeDocV1) -> Self {
        Self {
            doc,
            family_rating: None,
            times_cooked: 0,
            family_author: None,
            cover_photo: None,
        }
    }

    /// Puntuación determinista de relevancia gastronómica y afectiva familiar.
    pub fn editorial_priority_score(&self) -> u32 {
        let rating_pts = u32::from(self.family_rating.unwrap_or(3).min(5)) * 20;
        let cooked_pts = self.times_cooked.min(25) * 3;
        let note_pts = if self
            .doc
            .author_note
            .as_deref()
            .is_some_and(|n| !n.trim().is_empty())
        {
            25
        } else {
            0
        };
        let photo_pts = if self.cover_photo.is_some() { 10 } else { 0 };
        rating_pts + cooked_pts + note_pts + photo_pts
    }
}

/// Filtros opcionales elegidos por el usuario al crear un proyecto de libro.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookCurationOptions {
    pub theme_title: Option<String>,
    pub min_family_rating: Option<u8>,
    pub author_filter: Option<String>,
    pub only_with_family_notes: bool,
}

/// Resultado de curaduría local indicando si intervino el asistente del dispositivo o el motor determinista puro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuratedBookPlan {
    pub outline: BookOutline,
    pub used_on_device_assistant: bool,
    pub batches_processed: usize,
}

/// Curaduría local de capítulos equilibrados con enriquecimiento opcional vía `OnDeviceAssistant` en lotes compactos (`<= 50` títulos y `<= 3.200` caracteres).
///
/// Garantiza por contrato que las notas familiares (`author_note`) y los documentos `RecipeDocV1` permanecen 100 % intactos.
pub fn curate_book_chapters(
    recipes: &[CuratableRecipe],
    options: &BookCurationOptions,
    assistant: Option<&dyn OnDeviceAssistant>,
) -> Result<CuratedBookPlan, BookEngineError> {
    let filtered: Vec<&CuratableRecipe> = recipes
        .iter()
        .filter(|r| {
            if let Some(min_r) = options.min_family_rating {
                if r.family_rating.unwrap_or(0) < min_r {
                    return false;
                }
            }
            if let Some(ref wanted_author) = options.author_filter {
                let norm_wanted = normalize_search_text(wanted_author);
                if !norm_wanted.is_empty() {
                    let matches = r
                        .family_author
                        .as_deref()
                        .is_some_and(|a| normalize_search_text(a).contains(&norm_wanted));
                    if !matches {
                        return false;
                    }
                }
            }
            if options.only_with_family_notes
                && r.doc
                    .author_note
                    .as_deref()
                    .is_none_or(|n| n.trim().is_empty())
            {
                return false;
            }
            true
        })
        .collect();

    if filtered.is_empty() {
        return Err(BookEngineError::EmptyBookSelection);
    }

    // Si hay un asistente local disponible, procesamos en lotes compactos seguros (<= 50 recetas y <= 3.200 chars).
    if let Some(ai) = assistant {
        if ai.capability().is_available() {
            if let Some(ai_plan) = try_curate_with_batched_assistant(&filtered, options, ai) {
                return Ok(ai_plan);
            }
        }
    }

    let outline = deterministic_gastronomic_outline(&filtered, options);
    Ok(CuratedBookPlan {
        outline,
        used_on_device_assistant: false,
        batches_processed: 1,
    })
}

fn try_curate_with_batched_assistant(
    recipes: &[&CuratableRecipe],
    options: &BookCurationOptions,
    assistant: &dyn OnDeviceAssistant,
) -> Option<CuratedBookPlan> {
    let theme = options
        .theme_title
        .as_deref()
        .unwrap_or("Recetario Familiar de Casa");

    let mut batches: Vec<Vec<&CuratableRecipe>> = Vec::new();
    let mut current_batch: Vec<&CuratableRecipe> = Vec::new();
    let mut current_chars = 0usize;

    for r in recipes {
        let compact_line_len = r.doc.id.len() + r.doc.title.len() + 16;
        if !current_batch.is_empty()
            && (current_batch.len() >= SAFE_ASSISTANT_BATCH_RECIPES
                || current_chars + compact_line_len > SAFE_ASSISTANT_BATCH_CHARS)
        {
            batches.push(current_batch);
            current_batch = Vec::new();
            current_chars = 0;
        }
        current_chars += compact_line_len;
        current_batch.push(*r);
    }
    if !current_batch.is_empty() {
        batches.push(current_batch);
    }

    let mut merged_chapters: Vec<BookChapterPlan> = Vec::new();
    let mut suggested_title: Option<String> = None;

    for batch in &batches {
        let expected_ids: Vec<String> = batch.iter().map(|r| r.doc.id.clone()).collect();
        let compact_catalog = batch
            .iter()
            .map(|r| {
                let clean_title = r.doc.title.replace(['|', '\n', '\r'], " ");
                format!("{}|{}|{}", r.doc.id, clean_title, r.doc.category.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n");

        let batch_outline = assistant
            .organize_book_chapters(&compact_catalog, theme)
            .ok()?;
        batch_outline.validate_against_ids(&expected_ids).ok()?;

        if suggested_title.is_none() {
            suggested_title = batch_outline.book_title_suggestion;
        }
        for ch in batch_outline.chapters {
            if let Some(existing) = merged_chapters
                .iter_mut()
                .find(|c| normalize_search_text(&c.title) == normalize_search_text(&ch.title))
            {
                existing.recipe_ids.extend(ch.recipe_ids);
            } else {
                merged_chapters.push(ch);
            }
        }
    }

    let all_expected: Vec<String> = recipes.iter().map(|r| r.doc.id.clone()).collect();
    let merged = BookOutline {
        book_title_suggestion: suggested_title,
        chapters: merged_chapters,
    };
    merged.validate_against_ids(&all_expected).ok()?;

    Some(CuratedBookPlan {
        outline: merged,
        used_on_device_assistant: true,
        batches_processed: batches.len(),
    })
}

fn deterministic_gastronomic_outline(
    recipes: &[&CuratableRecipe],
    options: &BookCurationOptions,
) -> BookOutline {
    let chapter_specs: &[(DishCategory, &str, &str)] = &[
        (
            DishCategory::Starter,
            "Entrantes, Tapas y Ensaladas",
            "Para abrir mesa y compartir en familia",
        ),
        (
            DishCategory::Soup,
            "Platos de Cuchara y Reconfortantes",
            "Caldos, guisos suaves y tradición a fuego lento",
        ),
        (
            DishCategory::Main,
            "Platos Principales de la Casa",
            "Arroces, asados, pescados y recetas de domingo",
        ),
        (
            DishCategory::Sauce,
            "Salsas, Bases y Despensa",
            "Sofritos, aliños y acompañamientos esenciales",
        ),
        (
            DishCategory::Dessert,
            "Los Dulces y Postres Familiares",
            "Repostería casera, meriendas y sobremesas",
        ),
        (
            DishCategory::Drink,
            "Bebidas e Infusiones",
            "Refrescos naturales y bebidas de temporada",
        ),
    ];

    let mut buckets: HashMap<DishCategory, Vec<&CuratableRecipe>> = HashMap::new();
    for r in recipes {
        buckets.entry(r.doc.category).or_default().push(*r);
    }

    let mut chapters = Vec::new();
    for (cat, title, subtitle) in chapter_specs {
        if let Some(mut group) = buckets.remove(cat) {
            // Ordena primero por puntuación editorial familiar descendente y luego alfabéticamente por título
            group.sort_by(|a, b| {
                b.editorial_priority_score()
                    .cmp(&a.editorial_priority_score())
                    .then_with(|| a.doc.title.cmp(&b.doc.title))
            });

            chapters.push(BookChapterPlan {
                title: (*title).to_string(),
                subtitle: Some((*subtitle).to_string()),
                recipe_ids: group.into_iter().map(|r| r.doc.id.clone()).collect(),
            });
        }
    }

    BookOutline {
        book_title_suggestion: options
            .theme_title
            .clone()
            .or_else(|| Some("Las Recetas de Nuestra Familia".to_string())),
        chapters,
    }
}
