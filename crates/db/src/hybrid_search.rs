use recetario_domain::{normalize_search_text, DishCategory, FlavorProfile};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Dimensión fija de los embeddings almacenados en `recipes_vec` (`FLOAT[256]`, 1024 bytes LE).
pub const VECTOR_DIMS: usize = 256;
pub const VECTOR_BLOB_BYTES: usize = VECTOR_DIMS * 4;
pub const DEFAULT_RRF_K: f64 = 60.0;
/// Similitud coseno mínima para que un candidato vectorial entre en el ranking híbrido RRF.
pub const DEFAULT_MIN_VECTOR_COSINE_SIMILARITY: f64 = 0.18;

/// Restricciones explícitas extraídas determinísticamente de una consulta en lenguaje natural (`< 1 ms`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchFilters {
    pub max_total_minutes: Option<u16>,
    pub min_spicy: Option<u8>,
    pub max_spicy: Option<u8>,
    pub min_sweet: Option<u8>,
    pub min_umami: Option<u8>,
    pub min_sour: Option<u8>,
    pub category: Option<DishCategory>,
    pub required_dietary_flags: Vec<String>,
    pub excluded_ingredient_terms: Vec<String>,
}

/// Consulta descompuesta en filtros SQL duros + texto limpio para búsqueda léxica y vectorial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedQuery {
    pub raw_query: String,
    pub lexical_query: String,
    pub semantic_query: String,
    pub filters: SearchFilters,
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

struct FilterRegexes {
    max_minutes_num: Regex,
    in_minutes_num: Regex,
    sin_term: Regex,
}

fn filter_regexes() -> Option<&'static FilterRegexes> {
    static CACHE: OnceLock<Option<FilterRegexes>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let max_minutes_num = Regex::new(
                r"(?i)\b(?:en\s+menos\s+de|menos\s+de|maximo|max|hasta|<|<=)\s*(\d{1,3})\s*(?:minutos?|mins?|min)\b",
            )
            .ok()?;
            let in_minutes_num = Regex::new(
                r"(?i)\ben\s+(\d{1,3})\s*(?:minutos?|mins?|min)(?:\s+o\s+menos)?\b",
            )
            .ok()?;
            let sin_term =
                Regex::new(r"(?i)\bsin\s+([a-z0-9]+(?:\s+secos|\s+lacteos)?)\b").ok()?;
            Some(FilterRegexes {
                max_minutes_num,
                in_minutes_num,
                sin_term,
            })
        })
        .as_ref()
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
    for (i, chunk) in blob.chunks_exact(4).enumerate() {
        let arr: [u8; 4] = [chunk[0], chunk[1], chunk[2], chunk[3]];
        out[i] = f32::from_le_bytes(arr);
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

    for (ca, cb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let va = f64::from(f32::from_le_bytes([ca[0], ca[1], ca[2], ca[3]]));
        let vb = f64::from(f32::from_le_bytes([cb[0], cb[1], cb[2], cb[3]]));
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

/// Extrae en `< 1 ms` restricciones explícitas de tiempo, picante/sabor, categoría y dieta/alérgenos
/// de una búsqueda en español (`SPEC.md` §6.3).
pub fn extract_explicit_filters(raw_query: &str) -> ExtractedQuery {
    let norm = normalize_search_text(raw_query);
    let mut working = format!(" {norm} ");
    let mut filters = SearchFilters::default();

    // 1. Tiempo máximo explícito
    if working.contains(" menos de un cuarto de hora ")
        || working.contains(" en un cuarto de hora ")
    {
        filters.max_total_minutes = Some(15);
        working = working
            .replace(" menos de un cuarto de hora ", " ")
            .replace(" en un cuarto de hora ", " ");
    } else if working.contains(" menos de media hora ") || working.contains(" en media hora ") {
        filters.max_total_minutes = Some(30);
        working = working
            .replace(" menos de media hora ", " ")
            .replace(" en media hora ", " ");
    } else if working.contains(" menos de una hora ") || working.contains(" menos de 1 hora ") {
        filters.max_total_minutes = Some(60);
        working = working
            .replace(" menos de una hora ", " ")
            .replace(" menos de 1 hora ", " ");
    } else if let Some(rx) = filter_regexes() {
        if let Some(cap) = rx.max_minutes_num.captures(&norm) {
            if let Some(mins) = cap.get(1).and_then(|m| m.as_str().parse::<u16>().ok()) {
                if mins > 0 {
                    filters.max_total_minutes = Some(mins);
                }
            }
            if let Some(full) = cap.get(0) {
                working = working.replace(full.as_str(), " ");
            }
        } else if let Some(cap) = rx.in_minutes_num.captures(&norm) {
            if let Some(mins) = cap.get(1).and_then(|m| m.as_str().parse::<u16>().ok()) {
                if mins > 0 {
                    filters.max_total_minutes = Some(mins);
                }
            }
            if let Some(full) = cap.get(0) {
                working = working.replace(full.as_str(), " ");
            }
        }
    }
    if working.contains(" rapido ")
        || working.contains(" rapida ")
        || working.contains(" rapidos ")
        || working.contains(" rapidas ")
    {
        if filters.max_total_minutes.is_none() {
            filters.max_total_minutes = Some(30);
        }
        working = working
            .replace(" rapido ", " ")
            .replace(" rapida ", " ")
            .replace(" rapidos ", " ")
            .replace(" rapidas ", " ");
    }

    // 2. Picante y perfil de sabor
    if working.contains(" sin picante ")
        || working.contains(" nada picante ")
        || working.contains(" no picante ")
    {
        filters.max_spicy = Some(0);
        working = working
            .replace(" sin picante ", " ")
            .replace(" nada picante ", " ")
            .replace(" no picante ", " ");
    } else if working.contains(" muy picante ") || working.contains(" bastante picante ") {
        filters.min_spicy = Some(3);
        working = working
            .replace(" muy picante ", " ")
            .replace(" bastante picante ", " ");
    } else if working.contains(" con toque picante ")
        || working.contains(" toque picante ")
        || working.contains(" poco picante ")
        || working.contains(" picante ")
        || working.contains(" picantes ")
    {
        filters.min_spicy = Some(2);
        working = working
            .replace(" con toque picante ", " ")
            .replace(" toque picante ", " ")
            .replace(" un poco picante ", " ");
    }

    if working.contains(" muy dulce ") {
        filters.min_sweet = Some(4);
    }
    if working.contains(" toque acido ") || working.contains(" muy acido ") {
        filters.min_sour = Some(2);
    }
    if working.contains(" mucho umami ") || working.contains(" umami ") {
        filters.min_umami = Some(3);
    }

    // 3. Exclusiones dietéticas ("sin gluten", "sin lactosa", "sin huevo", "vegano", "vegetariano", "sin <ingrediente>")
    if working.contains(" celiaco ") || working.contains(" celiacos ") {
        push_unique(&mut filters.required_dietary_flags, "gluten_free");
        working = working
            .replace(" apto para celiacos ", " ")
            .replace(" para celiacos ", " ")
            .replace(" celiacos ", " ")
            .replace(" celiaco ", " ");
    }
    if working.contains(" vegano ") || working.contains(" vegana ") || working.contains(" veganos ")
    {
        push_unique(&mut filters.required_dietary_flags, "vegan");
        working = working
            .replace(" vegano ", " ")
            .replace(" vegana ", " ")
            .replace(" veganos ", " ");
    }
    if working.contains(" vegetariano ")
        || working.contains(" vegetariana ")
        || working.contains(" vegetarianos ")
    {
        push_unique(&mut filters.required_dietary_flags, "vegetarian");
        working = working
            .replace(" vegetariano ", " ")
            .replace(" vegetariana ", " ")
            .replace(" vegetarianos ", " ");
    }

    if let Some(rx) = filter_regexes() {
        let current_snapshot = working.clone();
        for cap in rx.sin_term.captures_iter(&current_snapshot) {
            let Some(term_match) = cap.get(1) else {
                continue;
            };
            let term = term_match.as_str().trim();
            match term {
                "gluten" => {
                    push_unique(&mut filters.required_dietary_flags, "gluten_free");
                }
                "lactosa" | "lacteos" | "leche" => {
                    push_unique(&mut filters.required_dietary_flags, "lactose_free");
                }
                "huevo" | "huevos" => {
                    push_unique(&mut filters.required_dietary_flags, "egg_free");
                }
                "prisa" | "complicaciones" | "horno" | "fuego" => {
                    continue;
                }
                other => {
                    push_unique(&mut filters.excluded_ingredient_terms, other);
                }
            }
            if let Some(full) = cap.get(0) {
                working = working.replace(full.as_str(), " ");
            }
        }
    }
    if working.contains(" rapido ")
        || working.contains(" rapida ")
        || working.contains(" rapidos ")
        || working.contains(" rapidas ")
    {
        if filters.max_total_minutes.is_none() {
            filters.max_total_minutes = Some(30);
        }
        working = working
            .replace(" rapido ", " ")
            .replace(" rapida ", " ")
            .replace(" rapidos ", " ")
            .replace(" rapidas ", " ");
    }

    // 4. Categoría explícita cuando el usuario pide claramente el tipo de plato
    if working.contains(" postre ") || working.contains(" postres ") {
        filters.category = Some(DishCategory::Dessert);
    } else if working.contains(" entrante ")
        || working.contains(" entrantes ")
        || working.contains(" aperitivo ")
        || working.contains(" aperitivos ")
    {
        filters.category = Some(DishCategory::Starter);
    } else if (working.contains(" salsa ") || working.contains(" salsas "))
        && !working.contains(" en salsa ")
        && !working.contains(" con salsa ")
    {
        filters.category = Some(DishCategory::Sauce);
    } else if working.contains(" bebida ") || working.contains(" bebidas ") {
        filters.category = Some(DishCategory::Drink);
    }

    let cleaned_lexical = working
        .split_whitespace()
        .filter(|&w| w != "plato" && w != "platos")
        .collect::<Vec<_>>()
        .join(" ");

    let semantic_query = if cleaned_lexical.is_empty() {
        norm.clone()
    } else {
        cleaned_lexical.clone()
    };

    ExtractedQuery {
        raw_query: raw_query.trim().to_string(),
        lexical_query: cleaned_lexical,
        semantic_query,
        filters,
    }
}

/// Comprueba si una receta satisface todas las restricciones explícitas extraídas.
pub fn recipe_matches_filters(
    category: DishCategory,
    total_minutes: u16,
    flavors: &FlavorProfile,
    dietary_flags: &[String],
    ingredients_text_norm: &str,
    filters: &SearchFilters,
) -> bool {
    if let Some(max_mins) = filters.max_total_minutes {
        if total_minutes > max_mins {
            return false;
        }
    }
    if let Some(cat) = filters.category {
        if category != cat {
            return false;
        }
    }
    if let Some(min_spicy) = filters.min_spicy {
        if flavors.spicy < min_spicy {
            return false;
        }
    }
    if let Some(max_spicy) = filters.max_spicy {
        if flavors.spicy > max_spicy {
            return false;
        }
    }
    if let Some(min_sweet) = filters.min_sweet {
        if flavors.sweet < min_sweet {
            return false;
        }
    }
    if let Some(min_umami) = filters.min_umami {
        if flavors.umami < min_umami {
            return false;
        }
    }
    if let Some(min_sour) = filters.min_sour {
        if flavors.sour < min_sour {
            return false;
        }
    }

    for req_flag in &filters.required_dietary_flags {
        if !dietary_flags.iter().any(|f| f == req_flag) {
            return false;
        }
    }

    let ing_words: Vec<&str> = ingredients_text_norm
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();

    for excluded in &filters.excluded_ingredient_terms {
        if excluded == "marisco" {
            for seafood in [
                "gamba",
                "langostino",
                "almeja",
                "mejillon",
                "calamar",
                "pulpo",
                "sepia",
                "cigala",
            ] {
                if ingredient_words_match_term(&ing_words, seafood) {
                    return false;
                }
            }
        } else if excluded == "frutos secos" {
            for nut in ["almendra", "nuez", "pinon", "avellana", "cacahuete"] {
                if ingredient_words_match_term(&ing_words, nut) {
                    return false;
                }
            }
        } else if ingredient_words_match_term(&ing_words, excluded.as_str()) {
            return false;
        }
    }

    true
}

fn is_spanish_plural_of(plural: &str, singular: &str) -> bool {
    if let Some(stem) = plural.strip_suffix('s') {
        if stem == singular {
            return true;
        }
    }
    if let Some(stem) = plural.strip_suffix("es") {
        if stem == singular {
            return true;
        }
    }
    if let (Some(p_stem), Some(s_stem)) = (plural.strip_suffix("ces"), singular.strip_suffix('z')) {
        if p_stem == s_stem {
            return true;
        }
    }
    false
}

fn words_match_singular_plural(a: &str, b: &str) -> bool {
    a == b || is_spanish_plural_of(a, b) || is_spanish_plural_of(b, a)
}

fn ingredient_words_match_term(ing_words: &[&str], term: &str) -> bool {
    let term_words: Vec<&str> = term
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    match term_words.as_slice() {
        [] => false,
        [single] => ing_words
            .iter()
            .any(|word| words_match_singular_plural(word, single)),
        multi => ing_words.windows(multi.len()).any(|window| {
            window
                .iter()
                .zip(multi.iter())
                .all(|(w, t)| words_match_singular_plural(w, t))
        }),
    }
}

fn push_unique(vec: &mut Vec<String>, item: &str) {
    if !vec.iter().any(|existing| existing == item) {
        vec.push(item.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
