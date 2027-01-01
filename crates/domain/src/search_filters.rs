use serde::{Deserialize, Serialize};

use crate::{normalize_search_text, DishCategory, FlavorProfile};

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

/// Consulta descompuesta en filtros duros + texto limpio para búsqueda léxica y vectorial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedQuery {
    pub raw_query: String,
    pub lexical_query: String,
    pub semantic_query: String,
    pub filters: SearchFilters,
}

fn is_minute_unit(word: &str) -> bool {
    matches!(word, "min" | "mins" | "minuto" | "minutos")
}

fn parse_small_minutes(word: &str) -> Option<u16> {
    if word.is_empty() || word.len() > 3 || !word.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mins = word.parse::<u16>().ok()?;
    (mins > 0).then_some(mins)
}

fn find_max_minutes_span(words: &[&str]) -> Option<(u16, usize, usize)> {
    for i in 0..words.len() {
        if i + 4 < words.len()
            && words[i] == "en"
            && words[i + 1] == "menos"
            && words[i + 2] == "de"
            && is_minute_unit(words[i + 4])
        {
            if let Some(mins) = parse_small_minutes(words[i + 3]) {
                return Some((mins, i, i + 5));
            }
        }
        if i + 3 < words.len()
            && words[i] == "menos"
            && words[i + 1] == "de"
            && is_minute_unit(words[i + 3])
        {
            if let Some(mins) = parse_small_minutes(words[i + 2]) {
                return Some((mins, i, i + 4));
            }
        }
        if i + 2 < words.len()
            && matches!(words[i], "maximo" | "max" | "hasta")
            && is_minute_unit(words[i + 2])
        {
            if let Some(mins) = parse_small_minutes(words[i + 1]) {
                return Some((mins, i, i + 3));
            }
        }
    }

    for i in 0..words.len() {
        if i + 2 < words.len() && words[i] == "en" && is_minute_unit(words[i + 2]) {
            if let Some(mins) = parse_small_minutes(words[i + 1]) {
                let end = if i + 4 < words.len() && words[i + 3] == "o" && words[i + 4] == "menos" {
                    i + 5
                } else {
                    i + 3
                };
                return Some((mins, i, end));
            }
        }
    }

    None
}

fn remove_word_span(words: &[&str], start: usize, end: usize) -> String {
    let mut kept = Vec::with_capacity(words.len());
    for (idx, word) in words.iter().enumerate() {
        if idx < start || idx >= end {
            kept.push(*word);
        }
    }
    if kept.is_empty() {
        " ".to_string()
    } else {
        format!(" {} ", kept.join(" "))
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
    } else {
        let words: Vec<&str> = working.split_whitespace().collect();
        if let Some((mins, start, end)) = find_max_minutes_span(&words) {
            filters.max_total_minutes = Some(mins);
            working = remove_word_span(&words, start, end);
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

    let words: Vec<&str> = working.split_whitespace().collect();
    let mut kept: Vec<&str> = Vec::with_capacity(words.len());
    let mut idx = 0;
    while idx < words.len() {
        if words[idx] == "sin" && idx + 1 < words.len() {
            let (term, span_end) = if idx + 2 < words.len()
                && (words[idx + 2] == "secos" || words[idx + 2] == "lacteos")
            {
                (format!("{} {}", words[idx + 1], words[idx + 2]), idx + 3)
            } else {
                (words[idx + 1].to_string(), idx + 2)
            };
            match term.as_str() {
                "gluten" => {
                    push_unique(&mut filters.required_dietary_flags, "gluten_free");
                    idx = span_end;
                    continue;
                }
                "lactosa" | "lacteos" | "leche" => {
                    push_unique(&mut filters.required_dietary_flags, "lactose_free");
                    idx = span_end;
                    continue;
                }
                "huevo" | "huevos" => {
                    push_unique(&mut filters.required_dietary_flags, "egg_free");
                    idx = span_end;
                    continue;
                }
                "prisa" | "complicaciones" | "horno" | "fuego" => {}
                other => {
                    push_unique(&mut filters.excluded_ingredient_terms, other);
                    idx = span_end;
                    continue;
                }
            }
        }
        kept.push(words[idx]);
        idx += 1;
    }
    working = if kept.is_empty() {
        " ".to_string()
    } else {
        format!(" {} ", kept.join(" "))
    };

    // 4. Categoría explícita cuando el usuario pide claramente el tipo de plato
    if working.contains(" postre ") || working.contains(" postres ") {
        filters.category = Some(DishCategory::Dessert);
        working = working.replace(" postre ", " ").replace(" postres ", " ");
    } else if working.contains(" entrante ")
        || working.contains(" entrantes ")
        || working.contains(" aperitivo ")
        || working.contains(" aperitivos ")
    {
        filters.category = Some(DishCategory::Starter);
        working = working
            .replace(" entrante ", " ")
            .replace(" entrantes ", " ")
            .replace(" aperitivo ", " ")
            .replace(" aperitivos ", " ");
    } else if (working.contains(" salsa ") || working.contains(" salsas "))
        && !working.contains(" en salsa ")
        && !working.contains(" con salsa ")
    {
        filters.category = Some(DishCategory::Sauce);
        working = working.replace(" salsa ", " ").replace(" salsas ", " ");
    } else if working.contains(" bebida ") || working.contains(" bebidas ") {
        filters.category = Some(DishCategory::Drink);
        working = working.replace(" bebida ", " ").replace(" bebidas ", " ");
    }

    let cleaned_lexical = working
        .split_whitespace()
        .filter(|&w| w != "plato" && w != "platos")
        .collect::<Vec<_>>()
        .join(" ");

    let semantic_query = if cleaned_lexical.is_empty() {
        norm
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
        // 0 es «no se sabe»: no se puede prometer que sea rápida.
        if total_minutes == 0 || total_minutes > max_mins {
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
