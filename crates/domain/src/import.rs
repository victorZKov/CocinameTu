//! Reglas puras de importación de recetas compartidas (`SHARING_SPEC.md` §5): detección de duplicados y
//! variantes, y preparación de la receta según la opción que elija el usuario. No tocan almacenamiento,
//! así que las comparten SQLite nativo (`crates/db`) y el navegador (`crates/wasm-web`).

use serde::{Deserialize, Serialize};

use crate::RecipeDocV1;

/// Motivo por el que una receta entrante se considera la misma que una local.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictMatch {
    /// Mismo `recipe.id`.
    RecipeId,
    /// Distinto `id`, pero mismo `slug` y mismo título.
    SlugAndTitle,
}

/// Resultado de comparar una receta entrante con el recetario local antes de importarla.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportConflict {
    /// No existe ninguna receta local equivalente: se guarda sin preguntar.
    New,
    /// Ya existe con el mismo contenido (la propia receta o una variante guardada antes): se ignora.
    Identical { existing_recipe_id: String },
    /// Existe una receta equivalente con contenido distinto: el usuario elige cómo resolverlo.
    Changed {
        existing_recipe_id: String,
        existing_title: String,
        matched_by: ConflictMatch,
    },
}

/// Las tres opciones que la interfaz ofrece ante un conflicto con cambios.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportResolution {
    /// Conserva la receta local intacta y guarda la recibida como variante vinculada.
    SaveAsFamilyVariant,
    /// Sustituye la receta local guardando la versión anterior en el historial.
    UpdateExisting,
    /// No importa la receta.
    Cancel,
}

/// Receta local candidata a compararse con una entrante.
#[derive(Debug, Clone, Copy)]
pub struct ExistingRecipeRef<'a> {
    pub doc: &'a RecipeDocV1,
    /// `id` de la receta de la que esta es variante familiar, si lo es.
    pub variant_of_recipe_id: Option<&'a str>,
}

/// Qué hay que escribir para importar una receta, una vez conocido el conflicto y la opción elegida.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportPlan {
    /// Guardar la receta recibida tal cual.
    SaveNew { doc: RecipeDocV1 },
    /// No escribir nada: ya existe con el mismo contenido.
    SkipIdentical { existing_recipe_id: String },
    /// Guardar `doc` (con identificadores nuevos) como variante de `variant_of_recipe_id`.
    SaveAsVariant {
        doc: RecipeDocV1,
        variant_of_recipe_id: String,
    },
    /// Sustituir la receta `existing_recipe_id` por `doc`, archivando antes su versión actual.
    UpdateExisting {
        doc: RecipeDocV1,
        existing_recipe_id: String,
    },
    /// El usuario canceló la importación de esta receta.
    Cancel,
    /// Hay conflicto con cambios y todavía falta que el usuario elija una opción.
    NeedsResolution {
        existing_recipe_id: String,
        existing_title: String,
    },
}

/// Compara una receta entrante con las recetas locales (`SHARING_SPEC.md` §5.3).
///
/// Son candidatas las recetas con el mismo `id` o con el mismo `slug` y título, además de las variantes
/// familiares de cualquiera de ellas. Si alguna candidata tiene el mismo contenido (ignorando
/// identificadores) el resultado es `Identical`; si hay candidatas pero ninguna coincide, `Changed`
/// respecto a la candidata principal (primero la de mismo `id`; después una receta que no sea variante);
/// si no hay ninguna, `New`.
pub fn detect_import_conflict(
    incoming: &RecipeDocV1,
    existing: &[ExistingRecipeRef<'_>],
) -> ImportConflict {
    let incoming_slug = incoming.slug();
    let incoming_title = incoming.title.trim();

    let mut primaries: Vec<(&ExistingRecipeRef<'_>, ConflictMatch)> = existing
        .iter()
        .filter_map(|candidate| {
            if candidate.doc.id == incoming.id {
                Some((candidate, ConflictMatch::RecipeId))
            } else if candidate.doc.title.trim() == incoming_title
                && candidate.doc.slug() == incoming_slug
            {
                Some((candidate, ConflictMatch::SlugAndTitle))
            } else {
                None
            }
        })
        .collect();

    if primaries.is_empty() {
        return ImportConflict::New;
    }

    // Orden estable: coincidencia por `id` primero; a igualdad, las recetas que no son variantes.
    primaries.sort_by_key(|(candidate, matched_by)| {
        (
            *matched_by != ConflictMatch::RecipeId,
            candidate.variant_of_recipe_id.is_some(),
        )
    });

    for (candidate, _) in &primaries {
        if candidate.doc.has_same_content_ignoring_ids(incoming) {
            return ImportConflict::Identical {
                existing_recipe_id: candidate.doc.id.clone(),
            };
        }
    }

    for other in existing {
        let is_variant_of_primary = other.variant_of_recipe_id.is_some_and(|parent_id| {
            primaries
                .iter()
                .any(|(primary, _)| primary.doc.id == parent_id)
        });
        if is_variant_of_primary && other.doc.has_same_content_ignoring_ids(incoming) {
            return ImportConflict::Identical {
                existing_recipe_id: other.doc.id.clone(),
            };
        }
    }

    match primaries.first() {
        Some((primary, matched_by)) => ImportConflict::Changed {
            existing_recipe_id: primary.doc.id.clone(),
            existing_title: primary.doc.title.clone(),
            matched_by: *matched_by,
        },
        None => ImportConflict::New,
    }
}

/// Decide qué escribir para una receta entrante dado su conflicto y la opción elegida por el usuario.
///
/// - Variante familiar: la receta se guarda con identificadores nuevos para no colisionar con la local.
/// - Actualizar: si la entrante llega con otro `id`, se guarda bajo el `id` de la receta local.
pub fn plan_import(
    incoming: &RecipeDocV1,
    conflict: &ImportConflict,
    resolution: Option<ImportResolution>,
) -> ImportPlan {
    match conflict {
        ImportConflict::New => ImportPlan::SaveNew {
            doc: incoming.clone(),
        },
        ImportConflict::Identical { existing_recipe_id } => ImportPlan::SkipIdentical {
            existing_recipe_id: existing_recipe_id.clone(),
        },
        ImportConflict::Changed {
            existing_recipe_id,
            existing_title,
            ..
        } => match resolution {
            None => ImportPlan::NeedsResolution {
                existing_recipe_id: existing_recipe_id.clone(),
                existing_title: existing_title.clone(),
            },
            Some(ImportResolution::Cancel) => ImportPlan::Cancel,
            Some(ImportResolution::SaveAsFamilyVariant) => ImportPlan::SaveAsVariant {
                doc: incoming.rekeyed_copy(),
                variant_of_recipe_id: existing_recipe_id.clone(),
            },
            Some(ImportResolution::UpdateExisting) => ImportPlan::UpdateExisting {
                doc: if incoming.id == *existing_recipe_id {
                    incoming.clone()
                } else {
                    incoming.rekeyed_as(existing_recipe_id)
                },
                existing_recipe_id: existing_recipe_id.clone(),
            },
        },
    }
}
