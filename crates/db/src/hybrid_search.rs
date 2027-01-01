use recetario_domain::DishCategory;
pub use recetario_domain::{
    extract_explicit_filters, recipe_matches_filters, ExtractedQuery, SearchFilters,
};
use serde::{Deserialize, Serialize};

/// Dimensión fija de los embeddings almacenados en `recipes_vec` (`FLOAT[256]`, 1024 bytes LE).
pub const VECTOR_DIMS: usize = 256;
pub const VECTOR_BLOB_BYTES: usize = VECTOR_DIMS * 4;
pub const DEFAULT_RRF_K: f64 = 60.0;
/// Similitud coseno mínima para que un candidato vectorial entre en el ranking híbrido RRF.
pub const DEFAULT_MIN_VECTOR_COSINE_SIMILARITY: f64 = 0.18;

/// Pesos BM25 por columna de `recipes_fts` (orden de `migrations.sql`):
/// 0. `recipe_id` (`UNINDEXED`): `0.0`
/// 1. `title`: `5.0`
/// 2. `ingredients_text`: `2.5`
/// 3. `author_note`: `1.5`
/// 4. `tags_text`: `1.0`
pub const RECIPES_FTS_BM25_WEIGHT_RECIPE_ID: f64 = 0.0;
pub const RECIPES_FTS_BM25_WEIGHT_TITLE: f64 = 5.0;
pub const RECIPES_FTS_BM25_WEIGHT_INGREDIENTS: f64 = 2.5;
pub const RECIPES_FTS_BM25_WEIGHT_AUTHOR_NOTE: f64 = 1.5;
pub const RECIPES_FTS_BM25_WEIGHT_TAGS: f64 = 1.0;

/// Expresión SQL `bm25(recipes_fts, ...)` compartida por todas las consultas FTS5 de recetas.
pub fn recipes_fts_bm25_sql() -> String {
    format!(
        "bm25(recipes_fts, {RECIPES_FTS_BM25_WEIGHT_RECIPE_ID:.1}, {RECIPES_FTS_BM25_WEIGHT_TITLE:.1}, {RECIPES_FTS_BM25_WEIGHT_INGREDIENTS:.1}, {RECIPES_FTS_BM25_WEIGHT_AUTHOR_NOTE:.1}, {RECIPES_FTS_BM25_WEIGHT_TAGS:.1})"
    )
}

/// Resultado de búsqueda puramente vectorial (`recipes_vec`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorSearchHit {
    pub recipe_id: String,
    pub title: String,
    pub dish_category: DishCategory,
    pub total_minutes: u16,
    pub cosine_similarity: f64,
    pub cosine_distance: f64,
}

/// Resultado combinado de búsqueda híbrida RRF (`recipes_fts` + `recipes_vec` + filtros explícitos).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HybridSearchHit {
    pub recipe_id: String,
    pub title: String,
    pub dish_category: DishCategory,
    pub total_minutes: u16,
    pub rrf_score: f64,
    pub fts_rank: Option<usize>,
    pub vec_rank: Option<usize>,
    pub cosine_similarity: Option<f64>,
}

/// Serializa un vector `FLOAT[256]` en formato binario IEEE-754 little-endian (`1024` bytes),
/// idéntico al layout binario `vec_f32` de `sqlite-vec`.
pub fn encode_f32_vec_le(vec: &[f32; VECTOR_DIMS]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(VECTOR_BLOB_BYTES);
    for &val in vec {
        bytes.extend_from_slice(&val.to_le_bytes());
    }
    bytes
}

/// Deserializa un blob little-endian de `1024` bytes a `[f32; 256]`.
pub fn decode_f32_vec_le(blob: &[u8]) -> Option<[f32; VECTOR_DIMS]> {
    if blob.len() != VECTOR_BLOB_BYTES {
        return None;
    }
    let mut out = [0.0_f32; VECTOR_DIMS];
    for (i, chunk) in blob.as_chunks::<4>().0.iter().enumerate() {
        out[i] = f32::from_le_bytes(*chunk);
    }
    Some(out)
}

/// Calcula la similitud coseno directamente sobre dos blobs little-endian `FLOAT[256]`.
pub fn blob_cosine_similarity(a: &[u8], b: &[u8]) -> Option<f64> {
    if a.len() != VECTOR_BLOB_BYTES || b.len() != VECTOR_BLOB_BYTES {
        return None;
    }
    let mut dot = 0.0_f64;
    let mut norm_a = 0.0_f64;
    let mut norm_b = 0.0_f64;

    for (ca, cb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()) {
        let va = f64::from(f32::from_le_bytes(*ca));
        let vb = f64::from(f32::from_le_bytes(*cb));
        dot += va * vb;
        norm_a += va * va;
        norm_b += vb * vb;
    }

    let denom = (norm_a * norm_b).sqrt();
    if denom <= 1e-12 || !denom.is_finite() {
        Some(0.0)
    } else {
        Some((dot / denom).clamp(-1.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::FlavorProfile;

    #[test]
    fn word_boundary_and_plural_matching_works_for_exclusions_seafood_and_nuts() {
        let mut filters = SearchFilters::default();
        filters.excluded_ingredient_terms.push("sal".to_string());
        // "ensalada", "salmon", "salsa" no deben coincidir con "sal"
        assert!(recipe_matches_filters(
            DishCategory::Main,
            20,
            &FlavorProfile::default(),
            &[],
            "ensalada de salmon con salsa verde",
            &filters,
        ));
        // "sal" como palabra completa sí excluye
        assert!(!recipe_matches_filters(
            DishCategory::Main,
            20,
            &FlavorProfile::default(),
            &[],
            "300 g de lentejas 1 pizca de sal",
            &filters,
        ));

        // Plurales en marisco y frutos secos
        let mut seafood_filters = SearchFilters::default();
        seafood_filters
            .excluded_ingredient_terms
            .push("marisco".to_string());
        assert!(!recipe_matches_filters(
            DishCategory::Main,
            20,
            &FlavorProfile::default(),
            &[],
            "200 g de mejillones y calamares",
            &seafood_filters,
        ));
        assert!(recipe_matches_filters(
            DishCategory::Main,
            20,
            &FlavorProfile::default(),
            &[],
            "200 g de merluza con patatas",
            &seafood_filters,
        ));

        let mut nuts_filters = SearchFilters::default();
        nuts_filters
            .excluded_ingredient_terms
            .push("frutos secos".to_string());
        assert!(!recipe_matches_filters(
            DishCategory::Dessert,
            20,
            &FlavorProfile::default(),
            &[],
            "100 g de nueces y almendras",
            &nuts_filters,
        ));
        assert!(!recipe_matches_filters(
            DishCategory::Dessert,
            20,
            &FlavorProfile::default(),
            &[],
            "50 g de pinones tostados",
            &nuts_filters,
        ));
        // Singular/plural directo en término excluido
        let mut ajo_filters = SearchFilters::default();
        ajo_filters
            .excluded_ingredient_terms
            .push("ajo".to_string());
        assert!(!recipe_matches_filters(
            DishCategory::Main,
            15,
            &FlavorProfile::default(),
            &[],
            "2 dientes de ajos tiernos",
            &ajo_filters,
        ));
        assert!(recipe_matches_filters(
            DishCategory::Main,
            15,
            &FlavorProfile::default(),
            &[],
            "pan majado a fuego bajo",
            &ajo_filters,
        ));
    }
}
