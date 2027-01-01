#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::collections::{BTreeSet, HashMap};

use recetario_domain::{
    normalize_search_text, round_culinary, CulinaryRole, CulinarySubstitution, DomainError,
    FoodCatalogEntry, IngredientItem, RecipeDocV1, SubstitutionGoal,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Volúmenes estándar de cocina casera española en mililitros (`SPEC.md` §6.2).
pub const ML_PER_CUCHARADA: f64 = 15.0;
pub const ML_PER_CUCHARADITA: f64 = 5.0;
pub const ML_PER_VASO: f64 = 240.0;
pub const ML_PER_VASITO: f64 = 120.0;
pub const ML_PER_TAZA: f64 = 240.0;
pub const ML_PER_TACITA: f64 = 100.0;
pub const ML_PER_PIZCA: f64 = 0.5;
pub const ML_PER_CHORRITO: f64 = 10.0;
pub const ML_PER_CHORRO: f64 = 25.0;

/// Pesos máximos razonables por unidad de porción/pieza pequeña para evitar usar el peso de la pieza entera.
pub const MAX_GRAMS_PER_DIENTE: f64 = 15.0;
pub const MAX_GRAMS_PER_SOBRE: f64 = 30.0;
pub const MAX_GRAMS_PER_HOJA: f64 = 15.0;
pub const MAX_GRAMS_PER_RAMA: f64 = 40.0;
pub const MAX_GRAMS_PER_REBANADA: f64 = 60.0;
pub const MAX_GRAMS_PER_LONCHA: f64 = 40.0;

/// Gramos de referencia por ración para normalizar los anillos visuales de macronutrientes.
pub const PROTEIN_RING_REF_G: f64 = 45.0;
pub const CARBS_RING_REF_G: f64 = 85.0;
pub const FAT_RING_REF_G: f64 = 45.0;

fn ring_fraction(grams: f64, reference_grams: f64) -> f64 {
    if !grams.is_finite() || grams <= 0.0 || !reference_grams.is_finite() || reference_grams <= 0.0
    {
        return 0.0;
    }
    (grams / reference_grams).clamp(0.0, 1.0)
}

/// Errores tipados y serializables del motor nutricional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum NutritionError {
    #[error("error de dominio: {0}")]
    Domain(#[from] DomainError),

    #[error("cantidad inválida para conversión a gramos: {0}")]
    InvalidQuantity(String),

    #[error("unidad de medida no reconocida: '{0}'")]
    UnrecognizedUnit(String),

    #[error("no se puede convertir '{unit}' a gramos sin información del alimento en el catálogo")]
    MissingCatalogDataForUnit { unit: String },
}

/// Clasificación canónica de unidades culinarias en español.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasureUnit {
    Milligram,
    Gram,
    Kilogram,
    Milliliter,
    Centiliter,
    Deciliter,
    Liter,
    Cucharada,
    Cucharadita,
    Vaso,
    Vasito,
    Taza,
    Tacita,
    Pizca,
    Chorrito,
    Chorro,
    Diente,
    Cabeza,
    Unidad,
    Sobre,
    Hoja,
    Rama,
    Lata,
    Rebanada,
    Loncha,
    Filete,
    Punado,
}

impl MeasureUnit {
    /// Nombre canónico en español para almacenar en `IngredientItem.quantity_unit`.
    pub const fn canonical_str(self) -> &'static str {
        match self {
            Self::Milligram => "mg",
            Self::Gram => "g",
            Self::Kilogram => "kg",
            Self::Milliliter => "ml",
            Self::Centiliter => "cl",
            Self::Deciliter => "dl",
            Self::Liter => "l",
            Self::Cucharada => "cucharada",
            Self::Cucharadita => "cucharadita",
            Self::Vaso => "vaso",
            Self::Vasito => "vasito",
            Self::Taza => "taza",
            Self::Tacita => "tacita",
            Self::Pizca => "pizca",
            Self::Chorrito => "chorrito",
            Self::Chorro => "chorro",
            Self::Diente => "diente",
            Self::Cabeza => "cabeza",
            Self::Unidad => "unidad",
            Self::Sobre => "sobre",
            Self::Hoja => "hoja",
            Self::Rama => "rama",
            Self::Lata => "lata",
            Self::Rebanada => "rebanada",
            Self::Loncha => "loncha",
            Self::Filete => "filete",
            Self::Punado => "punado",
        }
    }

    /// Parsea una unidad o abreviatura española (con o sin puntos/tildes/plurales).
    pub fn parse_spanish(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_matches('.');
        if trimmed.is_empty() {
            return None;
        }
        let norm = normalize_search_text(trimmed);
        match norm.as_str() {
            "mg" | "miligramo" | "miligramos" => Some(Self::Milligram),
            "g" | "gr" | "grs" | "gramo" | "gramos" => Some(Self::Gram),
            "kg" | "kgs" | "kilo" | "kilos" | "kilogramo" | "kilogramos" => Some(Self::Kilogram),
            "ml" | "mls" | "mililitro" | "mililitros" | "cm3" | "cc" => Some(Self::Milliliter),
            "cl" | "cls" | "centilitro" | "centilitros" => Some(Self::Centiliter),
            "dl" | "dls" | "decilitro" | "decilitros" => Some(Self::Deciliter),
            "l" | "lt" | "lts" | "litro" | "litros" => Some(Self::Liter),
            "cda" | "cdas" | "cucharada" | "cucharadas" | "cucharada sopera"
            | "cucharadas soperas" | "cs" | "c s" | "tbsp" => Some(Self::Cucharada),
            "cdta"
            | "cdtas"
            | "cdita"
            | "cditas"
            | "cucharadita"
            | "cucharaditas"
            | "cucharadita de postre"
            | "cucharaditas de postre"
            | "cucharadita de cafe"
            | "cucharaditas de cafe"
            | "cp"
            | "c p"
            | "c c"
            | "tsp" => Some(Self::Cucharadita),
            "vaso" | "vasos" | "vaso de agua" | "vasos de agua" => Some(Self::Vaso),
            "vasito" | "vasitos" | "vaso de vino" => Some(Self::Vasito),
            "taza" | "tazas" | "cup" | "cups" => Some(Self::Taza),
            "tacita" | "tacitas" | "taza de cafe" => Some(Self::Tacita),
            "pizca" | "pizcas" | "pellizco" | "pellizcos" | "puntita" | "hebra" | "hebras" => {
                Some(Self::Pizca)
            }
            "chorrito" | "chorritos" | "hilo" => Some(Self::Chorrito),
            "chorro" | "chorros" | "buen chorro" => Some(Self::Chorro),
            "diente" | "dientes" => Some(Self::Diente),
            "cabeza" | "cabezas" => Some(Self::Cabeza),
            "unidad" | "unidades" | "ud" | "uds" | "pieza" | "piezas" => Some(Self::Unidad),
            "sobre" | "sobres" | "sobrecito" => Some(Self::Sobre),
            "hoja" | "hojas" => Some(Self::Hoja),
            "rama" | "ramas" | "ramita" | "ramitas" | "tallo" | "tallos" => Some(Self::Rama),
            "lata" | "latas" | "bote" | "botes" => Some(Self::Lata),
            "rebanada" | "rebanadas" => Some(Self::Rebanada),
            "loncha" | "lonchas" => Some(Self::Loncha),
            "filete" | "filetes" | "rodaja" | "rodajas" | "lomo" | "lomos" | "medallon"
            | "medallones" => Some(Self::Filete),
            "punado" | "punados" | "punadito" => Some(Self::Punado),
            _ => None,
        }
    }
}

/// Convierte de forma 100 % determinista una cantidad y medida casera a gramos usando la densidad
/// o peso unitario medio del ingrediente en `food_catalog`.
pub fn convert_to_grams(
    quantity: f64,
    unit: Option<&str>,
    food: Option<&FoodCatalogEntry>,
) -> Result<f64, NutritionError> {
    if !quantity.is_finite() || quantity <= 0.0 {
        return Err(NutritionError::InvalidQuantity(quantity.to_string()));
    }

    let parsed_unit = match unit {
        Some(u) if !u.trim().is_empty() => Some(
            MeasureUnit::parse_spanish(u)
                .ok_or_else(|| NutritionError::UnrecognizedUnit(u.to_string()))?,
        ),
        _ => None,
    };

    let density = food
        .map(|f| f.density_g_per_ml)
        .filter(|d| *d > 0.0)
        .unwrap_or(1.0);
    let unit_weight = food.and_then(|f| f.avg_unit_weight_g).filter(|w| *w > 0.0);

    let grams = match parsed_unit {
        Some(MeasureUnit::Milligram) => quantity * 0.001,
        Some(MeasureUnit::Gram) => quantity,
        Some(MeasureUnit::Kilogram) => quantity * 1000.0,
        Some(MeasureUnit::Milliliter) => quantity * density,
        Some(MeasureUnit::Centiliter) => quantity * 10.0 * density,
        Some(MeasureUnit::Deciliter) => quantity * 100.0 * density,
        Some(MeasureUnit::Liter) => quantity * 1000.0 * density,
        Some(MeasureUnit::Cucharada) => quantity * ML_PER_CUCHARADA * density,
        Some(MeasureUnit::Cucharadita) => quantity * ML_PER_CUCHARADITA * density,
        Some(MeasureUnit::Vaso) => quantity * ML_PER_VASO * density,
        Some(MeasureUnit::Vasito) => quantity * ML_PER_VASITO * density,
        Some(MeasureUnit::Taza) => quantity * ML_PER_TAZA * density,
        Some(MeasureUnit::Tacita) => quantity * ML_PER_TACITA * density,
        Some(MeasureUnit::Pizca) => {
            if let Some(w) = unit_weight.filter(|w| *w < 1.0) {
                quantity * w
            } else {
                quantity * ML_PER_PIZCA * density
            }
        }
        Some(MeasureUnit::Chorrito) => quantity * ML_PER_CHORRITO * density,
        Some(MeasureUnit::Chorro) => quantity * ML_PER_CHORRO * density,
        Some(MeasureUnit::Diente) => {
            quantity
                * unit_weight
                    .filter(|w| *w <= MAX_GRAMS_PER_DIENTE)
                    .unwrap_or(5.0)
        }
        Some(MeasureUnit::Cabeza) => {
            // Una cabeza de ajos equivale a ~9 dientes (45g); para lechuga/col usa su peso unitario
            let base = match food.map(|f| f.food_id.as_str()) {
                Some("ajo") | None => 45.0,
                _ => unit_weight.unwrap_or(250.0),
            };
            quantity * base
        }
        Some(MeasureUnit::Sobre) => {
            quantity
                * unit_weight
                    .filter(|w| *w <= MAX_GRAMS_PER_SOBRE)
                    .unwrap_or(16.0)
        }
        Some(MeasureUnit::Hoja) => {
            let default_leaf = if food.is_some_and(|f| f.culinary_role == CulinaryRole::Vegetable) {
                10.0
            } else {
                0.5
            };
            quantity
                * unit_weight
                    .filter(|w| *w <= MAX_GRAMS_PER_HOJA)
                    .unwrap_or(default_leaf)
        }
        Some(MeasureUnit::Rama) => {
            quantity
                * unit_weight
                    .filter(|w| *w <= MAX_GRAMS_PER_RAMA)
                    .unwrap_or(3.0)
        }
        Some(MeasureUnit::Lata) => quantity * unit_weight.unwrap_or(120.0),
        Some(MeasureUnit::Rebanada) => {
            quantity
                * unit_weight
                    .filter(|w| *w <= MAX_GRAMS_PER_REBANADA)
                    .unwrap_or(30.0)
        }
        Some(MeasureUnit::Loncha) => {
            quantity
                * unit_weight
                    .filter(|w| *w <= MAX_GRAMS_PER_LONCHA)
                    .unwrap_or(20.0)
        }
        Some(MeasureUnit::Filete) => quantity * unit_weight.unwrap_or(160.0),
        Some(MeasureUnit::Punado) => quantity * 40.0,
        Some(MeasureUnit::Unidad) | None => {
            let weight = unit_weight.ok_or_else(|| NutritionError::MissingCatalogDataForUnit {
                unit: unit.unwrap_or("unidad").to_string(),
            })?;
            quantity * weight
        }
    };

    Ok(round_culinary(grams))
}

const DESCRIPTOR_STOPWORDS: &[&str] = &[
    "fresco",
    "fresca",
    "frescos",
    "frescas",
    "maduro",
    "madura",
    "maduros",
    "maduras",
    "picado",
    "picada",
    "picados",
    "picadas",
    "troceado",
    "troceada",
    "troceados",
    "troceadas",
    "pelado",
    "pelada",
    "pelados",
    "peladas",
    "cortado",
    "cortada",
    "laminado",
    "laminada",
    "grande",
    "grandes",
    "mediano",
    "mediana",
    "medianos",
    "medianas",
    "pequeno",
    "pequena",
    "pequenos",
    "pequenas",
    "casero",
    "casera",
    "limpio",
    "limpia",
    "limpios",
    "limpias",
    "tierno",
    "tierna",
    "tiernos",
    "tiernas",
    "fino",
    "fina",
    "finos",
    "finas",
    "grueso",
    "gruesa",
    "opcional",
    "gusto",
    "decorar",
    "freir",
    "cocinar",
    "hornear",
    "m",
    "l",
    "xl",
];

/// Índice en memoria de `food_catalog` optimizado para resolución léxica determinista en español.
#[derive(Debug, Clone)]
pub struct FoodCatalogIndex {
    entries: Vec<FoodCatalogEntry>,
    by_id: HashMap<String, usize>,
    by_alias: HashMap<String, usize>,
    /// Pares `(alias_normalizado, idx)` ordenados de mayor a menor longitud para coincidencia por frase más específica.
    sorted_phrases: Vec<(String, usize)>,
}

impl FoodCatalogIndex {
    pub fn new(entries: Vec<FoodCatalogEntry>) -> Self {
        let mut by_id = HashMap::with_capacity(entries.len());
        let mut by_alias = HashMap::with_capacity(entries.len() * 4);
        let mut phrase_set = Vec::new();

        for (idx, entry) in entries.iter().enumerate() {
            by_id.insert(entry.food_id.clone(), idx);

            let mut candidate_names = Vec::with_capacity(entry.aliases_es.len() + 2);
            candidate_names.push(entry.name_es.clone());
            candidate_names.push(entry.food_id.replace('_', " "));
            candidate_names.extend(entry.aliases_es.iter().cloned());

            for raw_name in candidate_names {
                let norm = normalize_search_text(&raw_name);
                if norm.is_empty() {
                    continue;
                }
                by_alias.entry(norm.clone()).or_insert(idx);
                phrase_set.push((norm.clone(), idx));

                let singular = spanish_singularize_phrase(&norm);
                if !singular.is_empty() && singular != norm {
                    by_alias.entry(singular.clone()).or_insert(idx);
                    phrase_set.push((singular, idx));
                }
            }
        }

        // Ordenar por número de palabras y longitud descendente para priorizar "aceite de oliva virgen extra" sobre "aceite"
        phrase_set.sort_by(|(a, idx_a), (b, idx_b)| {
            let words_a = a.split_whitespace().count();
            let words_b = b.split_whitespace().count();
            words_b
                .cmp(&words_a)
                .then_with(|| b.len().cmp(&a.len()))
                .then_with(|| idx_a.cmp(idx_b))
        });
        phrase_set.dedup_by(|a, b| a.0 == b.0);

        Self {
            entries,
            by_id,
            by_alias,
            sorted_phrases: phrase_set,
        }
    }

    pub fn entries(&self) -> &[FoodCatalogEntry] {
        &self.entries
    }

    pub fn get_by_id(&self, food_id: &str) -> Option<&FoodCatalogEntry> {
        self.by_id.get(food_id).map(|&idx| &self.entries[idx])
    }

    /// Resuelve un texto libre de ingrediente en español (ej. `"AOVE"`, `"tomates maduros pelados"`,
    /// `"dientes de ajo"`) hacia su entrada canónica del catálogo.
    pub fn resolve_food(&self, raw_text: &str) -> Option<&FoodCatalogEntry> {
        let norm = normalize_search_text(raw_text);
        if norm.is_empty() {
            return None;
        }

        // 1. Coincidencia exacta directa o singularizada (primero '-s', luego '-es')
        if let Some(&idx) = self.by_alias.get(&norm) {
            return Some(&self.entries[idx]);
        }
        let singular_candidates = spanish_singularize_phrase_candidates(&norm);
        for singular in &singular_candidates {
            if let Some(&idx) = self.by_alias.get(singular) {
                return Some(&self.entries[idx]);
            }
        }

        // 2. Coincidencia limpiando adjetivos/descriptores culinarios ("patatas medianas peladas" -> "patata")
        let cleaned = strip_culinary_descriptors(&norm);
        let cleaned_singular_candidates = if cleaned.is_empty() {
            Vec::new()
        } else {
            if let Some(&idx) = self.by_alias.get(&cleaned) {
                return Some(&self.entries[idx]);
            }
            let cands = spanish_singularize_phrase_candidates(&cleaned);
            for cleaned_sing in &cands {
                if let Some(&idx) = self.by_alias.get(cleaned_sing) {
                    return Some(&self.entries[idx]);
                }
            }
            cands
        };

        // 3. Subfrase más específica contenida en límites de palabra
        for (phrase, idx) in &self.sorted_phrases {
            if phrase.len() < 3 && phrase != "te" {
                continue;
            }
            if contains_whole_phrase(&norm, phrase) {
                return Some(&self.entries[*idx]);
            }
            for target in &singular_candidates {
                if !target.is_empty() && contains_whole_phrase(target, phrase) {
                    return Some(&self.entries[*idx]);
                }
            }
            if !cleaned.is_empty() && contains_whole_phrase(&cleaned, phrase) {
                return Some(&self.entries[*idx]);
            }
            for target in &cleaned_singular_candidates {
                if !target.is_empty() && contains_whole_phrase(target, phrase) {
                    return Some(&self.entries[*idx]);
                }
            }
        }

        None
    }

    /// Devuelve todas las entradas del catálogo contenidas como frases completas en `raw_text`,
    /// priorizando las coincidencias más específicas (mayor número de palabras y longitud)
    /// sin volver a emparejar subfrases ya cubiertas por una coincidencia más específica.
    pub fn resolve_all_foods(&self, raw_text: &str) -> Vec<&FoodCatalogEntry> {
        let norm = normalize_search_text(raw_text);
        if norm.is_empty() {
            return Vec::new();
        }

        let norm_words: Vec<&str> = norm.split_whitespace().collect();
        if norm_words.is_empty() {
            return Vec::new();
        }
        let sing_word_candidates: Vec<Vec<String>> = norm_words
            .iter()
            .map(|w| spanish_singularize_word_candidates(w))
            .collect();

        let connectors = [
            "de", "del", "la", "el", "los", "las", "en", "para", "al", "con", "sin", "y",
        ];
        let mut cleaned_pairs: Vec<(usize, &str)> = norm_words
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, tok)| !DESCRIPTOR_STOPWORDS.contains(tok))
            .collect();
        while cleaned_pairs
            .first()
            .is_some_and(|(_, tok)| connectors.contains(tok))
        {
            cleaned_pairs.remove(0);
        }
        while cleaned_pairs
            .last()
            .is_some_and(|(_, tok)| connectors.contains(tok))
        {
            cleaned_pairs.pop();
        }
        let cleaned_sing_candidates: Vec<Vec<String>> = cleaned_pairs
            .iter()
            .map(|(_, tok)| spanish_singularize_word_candidates(tok))
            .collect();

        let mut covered = vec![false; norm_words.len()];
        let mut matched_indices = Vec::new();

        for (phrase, idx) in &self.sorted_phrases {
            if phrase.len() < 3 && phrase != "te" {
                continue;
            }
            let needle_words: Vec<&str> = phrase.split_whitespace().collect();
            let n = needle_words.len();
            if n == 0 || n > norm_words.len() {
                continue;
            }

            let mut matched = false;

            // 1. Coincidencia sobre palabras normalizadas o singularizadas
            for start in 0..=norm_words.len() - n {
                let end = start + n;
                if covered[start..end].iter().any(|&c| c) {
                    continue;
                }
                let matches_norm = &norm_words[start..end] == needle_words.as_slice();
                let matches_sing = !matches_norm
                    && words_match_candidates(&sing_word_candidates[start..end], &needle_words);
                if matches_norm || matches_sing {
                    covered[start..end].fill(true);
                    matched = true;
                }
            }

            // 2. Coincidencia tras limpiar descriptores culinarios (por ejemplo, "harina fina de almendra")
            if !matched && n <= cleaned_pairs.len() {
                for start in 0..=cleaned_pairs.len() - n {
                    let end = start + n;
                    if cleaned_pairs[start..end]
                        .iter()
                        .any(|(orig_idx, _)| covered[*orig_idx])
                    {
                        continue;
                    }
                    let matches_cleaned = cleaned_pairs[start..end]
                        .iter()
                        .map(|(_, w)| *w)
                        .eq(needle_words.iter().copied());
                    let matches_cleaned_sing = !matches_cleaned
                        && words_match_candidates(
                            &cleaned_sing_candidates[start..end],
                            &needle_words,
                        );
                    if matches_cleaned || matches_cleaned_sing {
                        for (orig_idx, _) in &cleaned_pairs[start..end] {
                            covered[*orig_idx] = true;
                        }
                        matched = true;
                    }
                }
            }

            if matched && !matched_indices.contains(idx) {
                matched_indices.push(*idx);
            }
        }

        matched_indices
            .into_iter()
            .map(|idx| &self.entries[idx])
            .collect()
    }
}

fn spanish_singularize_word(word: &str) -> String {
    if word.len() <= 3 {
        return word.to_string();
    }
    if let Some(stem) = word.strip_suffix("ces") {
        // nueces -> nuez
        return format!("{stem}z");
    }
    if let Some(stem) = word.strip_suffix("ones") {
        // limones -> limon, champinones -> champinon
        return format!("{stem}on");
    }
    if let Some(stem) = word.strip_suffix('s') {
        if stem.ends_with(['a', 'e', 'i', 'o', 'u']) {
            return stem.to_string();
        }
    }
    word.to_string()
}

fn spanish_singularize_word_candidates(word: &str) -> Vec<String> {
    let primary = spanish_singularize_word(word);
    let mut candidates = vec![primary.clone()];
    if word.len() > 3 && !word.ends_with("ces") && !word.ends_with("ones") {
        if let Some(stem) = word.strip_suffix("es") {
            if !stem.is_empty() && stem != primary {
                candidates.push(stem.to_string());
            }
        }
    }
    candidates
}

fn spanish_singularize_phrase(phrase: &str) -> String {
    phrase
        .split_whitespace()
        .map(spanish_singularize_word)
        .collect::<Vec<_>>()
        .join(" ")
}

fn spanish_singularize_phrase_candidates(phrase: &str) -> Vec<String> {
    let word_candidates: Vec<Vec<String>> = phrase
        .split_whitespace()
        .map(spanish_singularize_word_candidates)
        .collect();
    if word_candidates.is_empty() {
        return Vec::new();
    }

    let ambiguous_count = word_candidates.iter().filter(|c| c.len() > 1).count();
    let mut phrases = Vec::new();
    if ambiguous_count <= 4 {
        fn expand<'a>(
            idx: usize,
            word_candidates: &'a [Vec<String>],
            current: &mut Vec<&'a str>,
            out: &mut Vec<String>,
        ) {
            if idx == word_candidates.len() {
                out.push(current.join(" "));
                return;
            }
            for cand in &word_candidates[idx] {
                current.push(cand.as_str());
                expand(idx + 1, word_candidates, current, out);
                current.pop();
            }
        }
        let mut current = Vec::with_capacity(word_candidates.len());
        expand(0, &word_candidates, &mut current, &mut phrases);
    } else {
        let primary: Vec<&str> = word_candidates
            .iter()
            .filter_map(|c| c.first().map(String::as_str))
            .collect();
        phrases.push(primary.join(" "));
        let secondary: Vec<&str> = word_candidates
            .iter()
            .filter_map(|c| c.last().map(String::as_str))
            .collect();
        let secondary_joined = secondary.join(" ");
        if phrases.first().map(String::as_str) != Some(secondary_joined.as_str()) {
            phrases.push(secondary_joined);
        }
    }
    phrases
}

fn words_match_candidates(candidates: &[Vec<String>], needle_words: &[&str]) -> bool {
    candidates.len() == needle_words.len()
        && candidates
            .iter()
            .zip(needle_words.iter())
            .all(|(word_cands, needle)| word_cands.iter().any(|c| c == needle))
}

fn strip_culinary_descriptors(norm: &str) -> String {
    let connectors = [
        "de", "del", "la", "el", "los", "las", "en", "para", "al", "con", "sin", "y",
    ];
    let tokens: Vec<&str> = norm
        .split_whitespace()
        .filter(|tok| !DESCRIPTOR_STOPWORDS.contains(tok))
        .collect();

    // Recortar preposiciones colgantes al principio o final
    let mut start = 0;
    let mut end = tokens.len();
    while start < end && connectors.contains(&tokens[start]) {
        start += 1;
    }
    while end > start && connectors.contains(&tokens[end - 1]) {
        end -= 1;
    }

    tokens[start..end].join(" ")
}

fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if haystack == needle {
        return true;
    }
    let hay_words: Vec<&str> = haystack.split_whitespace().collect();
    let needle_words: Vec<&str> = needle.split_whitespace().collect();
    if needle_words.is_empty() || needle_words.len() > hay_words.len() {
        return false;
    }
    hay_words
        .windows(needle_words.len())
        .any(|window| window == needle_words.as_slice())
}

/// Desglose nutricional exacto (en totales de receta o por ración).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct MacroBreakdown {
    pub kcal: f64,
    pub protein_g: f64,
    pub carbs_g: f64,
    pub sugars_g: f64,
    pub fat_g: f64,
    pub saturated_fat_g: f64,
    pub fiber_g: f64,
    pub sodium_mg: f64,
}

impl MacroBreakdown {
    pub fn from_food_and_grams(food: &FoodCatalogEntry, grams: f64) -> Self {
        let factor = grams / 100.0;
        Self {
            kcal: food.kcal_100g * factor,
            protein_g: food.protein_g * factor,
            carbs_g: food.carbs_g * factor,
            sugars_g: food.sugars_g * factor,
            fat_g: food.fat_g * factor,
            saturated_fat_g: food.saturated_fat_g * factor,
            fiber_g: food.fiber_g * factor,
            sodium_mg: food.sodium_mg * factor,
        }
    }

    pub fn add_assign(&mut self, other: &Self) {
        self.kcal += other.kcal;
        self.protein_g += other.protein_g;
        self.carbs_g += other.carbs_g;
        self.sugars_g += other.sugars_g;
        self.fat_g += other.fat_g;
        self.saturated_fat_g += other.saturated_fat_g;
        self.fiber_g += other.fiber_g;
        self.sodium_mg += other.sodium_mg;
    }

    pub fn divide_by(&self, divisor: f64) -> Self {
        if divisor <= 0.0 {
            return Self::default();
        }
        Self {
            kcal: round_culinary(self.kcal / divisor),
            protein_g: round_culinary(self.protein_g / divisor),
            carbs_g: round_culinary(self.carbs_g / divisor),
            sugars_g: round_culinary(self.sugars_g / divisor),
            fat_g: round_culinary(self.fat_g / divisor),
            saturated_fat_g: round_culinary(self.saturated_fat_g / divisor),
            fiber_g: round_culinary(self.fiber_g / divisor),
            sodium_mg: round_culinary(self.sodium_mg / divisor),
        }
    }

    pub fn rounded(&self) -> Self {
        self.divide_by(1.0)
    }
}

/// Contribución nutricional individual de un ingrediente dentro de la receta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IngredientNutritionContribution {
    pub ingredient_id: String,
    pub display_text: String,
    pub canonical_food_id: Option<String>,
    pub resolved_grams: Option<f64>,
    pub macros: Option<MacroBreakdown>,
    pub allergens: Vec<String>,
}

/// Informe determinista completo de nutrición, alérgenos y cobertura (`SPEC.md` §6.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NutritionReport {
    pub servings_base: u8,
    pub per_serving: MacroBreakdown,
    pub total_recipe: MacroBreakdown,
    /// Fracción normalizada `[0.0, 1.0]` respecto a `PROTEIN_RING_REF_G`.
    pub protein_ring_fraction: f64,
    /// Fracción normalizada `[0.0, 1.0]` respecto a `CARBS_RING_REF_G`.
    pub carbs_ring_fraction: f64,
    /// Fracción normalizada `[0.0, 1.0]` respecto a `FAT_RING_REF_G`.
    pub fat_ring_fraction: f64,
    pub allergens: Vec<String>,
    pub dietary_flags: Vec<String>,
    pub resolved_ingredients: usize,
    pub total_ingredients: usize,
    /// Porcentaje `[0.0, 100.0]` de ingredientes de la receta con gramos y alimento resueltos.
    pub confidence_coverage: f64,
    pub breakdown: Vec<IngredientNutritionContribution>,
}

/// Sugerencia determinista de mejora culinaria verificada contra `culinary_substitutions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubstitutionSuggestion {
    pub rule_id: String,
    pub target_goal: SubstitutionGoal,
    pub ingredient_display_text: String,
    pub matched_food_id: String,
    pub original_grams: Option<f64>,
    pub suggested_grams: Option<f64>,
    /// Porcentaje `[0.0, 100.0]` del nutriente objetivo que aporta el ingrediente,
    /// o `None` en objetivos sin reducción porcentual (como `BoostUmami`).
    pub nutrient_share_pct: Option<f64>,
    pub fact_summary_es: String,
    pub replacement_text_es: String,
    pub technique_note_es: Option<String>,
}

/// Enriquece en sitio un ingrediente resolviendo su `canonical_food_id` y `normalized_grams` si faltan.
pub fn enrich_ingredient_with_catalog(ing: &mut IngredientItem, catalog: &FoodCatalogIndex) {
    let food = ing
        .canonical_food_id
        .as_deref()
        .and_then(|id| catalog.get_by_id(id))
        .or_else(|| catalog.resolve_food(&ing.display_text));

    if let Some(entry) = food {
        if ing.canonical_food_id.is_none() {
            ing.canonical_food_id = Some(entry.food_id.clone());
        }
        if ing.normalized_grams.is_none() {
            if let Some(qty) = ing.quantity_value {
                if let Ok(grams) = convert_to_grams(qty, ing.quantity_unit.as_deref(), Some(entry))
                {
                    ing.normalized_grams = Some(grams);
                }
            }
        }
    } else if ing.normalized_grams.is_none() {
        if let Some(qty) = ing.quantity_value {
            if let Ok(grams) = convert_to_grams(qty, ing.quantity_unit.as_deref(), None) {
                ing.normalized_grams = Some(grams);
            }
        }
    }
}

/// Calcula de forma exacta los macronutrientes por ración, alérgenos, banderas dietéticas
/// y porcentaje `confidence_coverage` de una receta (`SPEC.md` §6.2).
pub fn analyze_recipe_nutrition(
    recipe: &RecipeDocV1,
    catalog: &FoodCatalogIndex,
) -> Result<NutritionReport, NutritionError> {
    recipe.validate()?;

    let mut total_macros = MacroBreakdown::default();
    let mut allergen_set = BTreeSet::new();
    let mut breakdown = Vec::with_capacity(recipe.ingredients.len());

    let mut countable_total = 0_usize;
    let mut resolved_count = 0_usize;
    let mut all_resolved = true;
    let mut all_foods_identified = true;

    for ing in &recipe.ingredients {
        let food = ing
            .canonical_food_id
            .as_deref()
            .and_then(|id| catalog.get_by_id(id))
            .or_else(|| catalog.resolve_food(&ing.display_text));

        if food.is_none() {
            all_foods_identified = false;
        }

        let resolved_grams = ing.normalized_grams.or_else(|| {
            ing.quantity_value
                .and_then(|qty| convert_to_grams(qty, ing.quantity_unit.as_deref(), food).ok())
        });

        let mut ing_allergen_set = BTreeSet::new();
        if let Some(entry) = food {
            for allergen in &entry.allergens {
                ing_allergen_set.insert(allergen.clone());
            }
        }
        for entry in catalog.resolve_all_foods(&ing.display_text) {
            for allergen in &entry.allergens {
                ing_allergen_set.insert(allergen.clone());
            }
        }
        for allergen in &ing_allergen_set {
            allergen_set.insert(allergen.clone());
        }
        let ing_allergens: Vec<String> = ing_allergen_set.into_iter().collect();

        if !ing.optional {
            countable_total += 1;
        }

        let macros = match (food, resolved_grams) {
            (Some(entry), Some(grams)) => {
                if !ing.optional {
                    resolved_count += 1;
                }
                let m = MacroBreakdown::from_food_and_grams(entry, grams);
                total_macros.add_assign(&m);
                Some(m.rounded())
            }
            _ => {
                if !ing.optional {
                    all_resolved = false;
                }
                None
            }
        };

        breakdown.push(IngredientNutritionContribution {
            ingredient_id: ing.id.clone(),
            display_text: ing.display_text.clone(),
            canonical_food_id: food.map(|f| f.food_id.clone()),
            resolved_grams,
            macros,
            allergens: ing_allergens,
        });
    }

    // Si todos los ingredientes fueran opcionales, evaluar sobre el total de ingredientes
    let (denominator, numerator) = if countable_total > 0 {
        (countable_total, resolved_count)
    } else {
        let n = breakdown.iter().filter(|b| b.macros.is_some()).count();
        (recipe.ingredients.len(), n)
    };

    let confidence_coverage = if denominator == 0 {
        0.0
    } else {
        round_culinary((numerator as f64 / denominator as f64) * 100.0)
    };

    let servings = f64::from(recipe.servings_base);
    let per_serving = total_macros.divide_by(servings);
    let total_rounded = total_macros.rounded();
    let allergens: Vec<String> = allergen_set.into_iter().collect();

    // Solo certificamos banderas dietéticas de ausencia de alérgeno cuando la cobertura de no-opcionales es completa
    // y todos los ingredientes (incluidos los opcionales) están identificados en el catálogo
    let mut dietary_flags = Vec::new();
    if all_resolved && all_foods_identified && countable_total > 0 {
        if !allergens.iter().any(|a| a == "gluten") {
            dietary_flags.push("gluten_free".to_string());
        }
        if !allergens.iter().any(|a| a == "milk") {
            dietary_flags.push("lactose_free".to_string());
        }
        if !allergens.iter().any(|a| a == "egg") {
            dietary_flags.push("egg_free".to_string());
        }
    }

    let protein_ring_fraction = ring_fraction(per_serving.protein_g, PROTEIN_RING_REF_G);
    let carbs_ring_fraction = ring_fraction(per_serving.carbs_g, CARBS_RING_REF_G);
    let fat_ring_fraction = ring_fraction(per_serving.fat_g, FAT_RING_REF_G);

    Ok(NutritionReport {
        servings_base: recipe.servings_base,
        per_serving,
        total_recipe: total_rounded,
        protein_ring_fraction,
        carbs_ring_fraction,
        fat_ring_fraction,
        allergens,
        dietary_flags,
        resolved_ingredients: numerator,
        total_ingredients: denominator,
        confidence_coverage,
        breakdown,
    })
}

/// Genera sugerencias técnicas verificadas cruzando los ingredientes de la receta y su peso nutricional
/// real contra `culinary_substitutions` (`SPEC.md` §6.2).
pub fn suggest_substitutions(
    recipe: &RecipeDocV1,
    report: &NutritionReport,
    catalog: &FoodCatalogIndex,
    rules: &[CulinarySubstitution],
    goal_filter: Option<SubstitutionGoal>,
) -> Vec<SubstitutionSuggestion> {
    let mut ranked_suggestions: Vec<(SubstitutionSuggestion, usize)> = Vec::new();

    for contrib in &report.breakdown {
        let Some(ref food_id) = contrib.canonical_food_id else {
            continue;
        };
        let Some(food_entry) = catalog.get_by_id(food_id) else {
            continue;
        };

        for goal in [
            SubstitutionGoal::LowerFat,
            SubstitutionGoal::GlutenFree,
            SubstitutionGoal::Vegan,
            SubstitutionGoal::BoostUmami,
            SubstitutionGoal::ReduceSugar,
        ] {
            if let Some(filter) = goal_filter {
                if filter != goal {
                    continue;
                }
            }

            // Para sin gluten, sugerir solo si el ingrediente realmente aporta el alérgeno gluten
            if goal == SubstitutionGoal::GlutenFree
                && !food_entry.allergens.iter().any(|a| a == "gluten")
            {
                continue;
            }

            // Para vegano, sugerir solo si es de origen animal (alérgenos huevo/leche/pescado/marisco o carne)
            if goal == SubstitutionGoal::Vegan && !is_non_vegan_food(food_entry) {
                continue;
            }

            // Priorizar regla específica por `from_food_id` frente a regla genérica por `from_culinary_role`
            let matched_rule = rules
                .iter()
                .enumerate()
                .find(|(_, r)| {
                    r.target_goal == goal && r.from_food_id.as_deref() == Some(food_id.as_str())
                })
                .or_else(|| {
                    rules.iter().enumerate().find(|(_, r)| {
                        r.target_goal == goal
                            && r.from_food_id.is_none()
                            && r.from_culinary_role == Some(food_entry.culinary_role)
                    })
                });

            let Some((rule_idx, rule)) = matched_rule else {
                continue;
            };

            let (share_pct, fact_summary_es) = build_fact_attribution(
                goal,
                food_entry,
                contrib,
                &report.total_recipe,
                recipe.servings_base,
            );

            let suggested_grams = contrib
                .resolved_grams
                .map(|g| round_culinary(g * rule.gram_ratio));

            ranked_suggestions.push((
                SubstitutionSuggestion {
                    rule_id: rule.id.clone(),
                    target_goal: goal,
                    ingredient_display_text: contrib.display_text.clone(),
                    matched_food_id: food_id.clone(),
                    original_grams: contrib.resolved_grams,
                    suggested_grams,
                    nutrient_share_pct: share_pct,
                    fact_summary_es,
                    replacement_text_es: rule.replacement_text_es.clone(),
                    technique_note_es: rule.technique_note_es.clone(),
                },
                rule_idx,
            ));
        }
    }

    // Ordenar primero por mayor impacto nutricional porcentual; para `BoostUmami` (`None`),
    // ordenar de forma explícita por el orden de la regla en el catálogo.
    ranked_suggestions.sort_by(|(a, idx_a), (b, idx_b)| {
        let sa = a.nutrient_share_pct.unwrap_or(0.0);
        let sb = b.nutrient_share_pct.unwrap_or(0.0);
        sb.partial_cmp(&sa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                if a.target_goal == SubstitutionGoal::BoostUmami
                    && b.target_goal == SubstitutionGoal::BoostUmami
                {
                    idx_a.cmp(idx_b)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    });

    ranked_suggestions.into_iter().map(|(s, _)| s).collect()
}

fn is_non_vegan_food(food: &FoodCatalogEntry) -> bool {
    let animal_allergens = ["milk", "egg", "fish", "crustaceans", "molluscs"];
    if food
        .allergens
        .iter()
        .any(|a| animal_allergens.contains(&a.as_str()))
    {
        return true;
    }
    if food.culinary_role == CulinaryRole::Dairy {
        return true;
    }
    let plant_proteins = [
        "garbanzos_secos",
        "garbanzos_cocidos",
        "lentejas",
        "lentejas_cocidas",
        "alubias_blancas",
        "alubias_pintas",
        "tofu",
        "soja_texturizada",
    ];
    if food.culinary_role == CulinaryRole::Protein
        && !plant_proteins.contains(&food.food_id.as_str())
    {
        return true;
    }
    matches!(
        food.food_id.as_str(),
        "miel" | "manteca_cerdo" | "panceta" | "caldo_pollo"
    )
}

fn build_fact_attribution(
    goal: SubstitutionGoal,
    food: &FoodCatalogEntry,
    contrib: &IngredientNutritionContribution,
    totals: &MacroBreakdown,
    servings: u8,
) -> (Option<f64>, String) {
    match goal {
        SubstitutionGoal::LowerFat => {
            if let Some(m) = contrib.macros {
                if totals.saturated_fat_g > 0.1 && m.saturated_fat_g > 0.05 {
                    let pct = round_culinary((m.saturated_fat_g / totals.saturated_fat_g) * 100.0)
                        .clamp(0.0, 100.0);
                    return (
                        Some(pct),
                        format!(
                            "El {pct:.0} % de la grasa saturada del plato viene de {} ({:.1} g en total).",
                            food.name_es.to_lowercase(),
                            m.saturated_fat_g
                        ),
                    );
                }
                if totals.fat_g > 0.1 {
                    let pct = round_culinary((m.fat_g / totals.fat_g) * 100.0).clamp(0.0, 100.0);
                    return (
                        Some(pct),
                        format!(
                            "Aporta el {pct:.0} % de la grasa total de la receta ({:.0} calorías para {servings} personas).",
                            m.kcal
                        ),
                    );
                }
            }
            (None, format!("Lo que más grasa aporta: {}.", food.name_es))
        }
        SubstitutionGoal::ReduceSugar => {
            if let Some(m) = contrib.macros {
                if totals.sugars_g > 0.1 && m.sugars_g > 0.05 {
                    let pct =
                        round_culinary((m.sugars_g / totals.sugars_g) * 100.0).clamp(0.0, 100.0);
                    return (
                        Some(pct),
                        format!(
                            "El {pct:.0} % del azúcar viene de {} ({:.1} g en total).",
                            food.name_es.to_lowercase(),
                            m.sugars_g
                        ),
                    );
                }
            }
            (None, format!("Lleva azúcar: {}.", food.name_es))
        }
        SubstitutionGoal::GlutenFree => (Some(100.0), format!("{} contiene gluten.", food.name_es)),
        SubstitutionGoal::Vegan => (
            Some(100.0),
            format!("{} es de origen animal.", food.name_es),
        ),
        SubstitutionGoal::BoostUmami => (
            None,
            format!("Puedes darle más sabor a {}.", food.name_es.to_lowercase()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::{
        new_uuid_v7, Difficulty, DishCategory, FlavorProfile, ScalingMode, StepItem,
    };
    use seed_builder::{default_culinary_substitutions, default_food_catalog};

    #[test]
    fn converts_spanish_household_measures_matching_spec_examples() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());

        // SPEC §6.2: 1 taza de harina (240 ml * 0.55) = 132.0 g
        let harina = catalog.resolve_food("harina de trigo").expect("harina");
        let g_harina = convert_to_grams(1.0, Some("taza"), Some(harina)).expect("taza harina");
        assert_eq!(g_harina, 132.0);

        // SPEC §6.2: 1 cucharada de AOVE (15 ml * 0.91) = 13.65 g
        let aove = catalog.resolve_food("AOVE").expect("aove");
        let g_aove = convert_to_grams(1.0, Some("cda"), Some(aove)).expect("cda aove");
        assert_eq!(g_aove, 13.65);

        // 1/2 vaso de leche entera (0.5 * 240 * 1.03) = 123.6 g
        let leche = catalog.resolve_food("leche").expect("leche");
        let g_leche = convert_to_grams(0.5, Some("vaso"), Some(leche)).expect("vaso leche");
        assert_eq!(g_leche, 123.6);

        // 3 dientes de ajo (3 * 5.0) = 15.0 g
        let ajo = catalog.resolve_food("dientes de ajo").expect("ajo");
        let g_ajo = convert_to_grams(3.0, Some("dientes"), Some(ajo)).expect("dientes ajo");
        assert_eq!(g_ajo, 15.0);

        // 2 huevos M sin unidad explícita (2 * 55.0) = 110.0 g
        let huevo = catalog.resolve_food("huevos M").expect("huevo");
        let g_huevo = convert_to_grams(2.0, None, Some(huevo)).expect("2 huevos");
        assert_eq!(g_huevo, 110.0);
    }

    #[test]
    fn computes_exact_macros_allergens_coverage_and_substitutions() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let subs = default_culinary_substitutions();

        let doc = RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Salsa cremosa con nata y harina".to_string(),
            author_note: None,
            servings_base: 4,
            prep_minutes: 5,
            cook_minutes: 10,
            difficulty: Difficulty::Easy,
            category: DishCategory::Sauce,
            flavors: FlavorProfile::default(),
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "200 ml de nata para cocinar".to_string(),
                    canonical_food_id: None,
                    quantity_value: Some(200.0),
                    quantity_unit: Some("ml".to_string()),
                    normalized_grams: None,
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "2 cdas de harina de trigo".to_string(),
                    canonical_food_id: None,
                    quantity_value: Some(2.0),
                    quantity_unit: Some("cdas".to_string()),
                    normalized_grams: None,
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
            ],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Cocinar removiendo 10 min.".to_string(),
                timer_seconds: Some(600),
                temperature_celsius: None,
            }],
        };

        let report = analyze_recipe_nutrition(&doc, &catalog).expect("nutrition ok");
        assert_eq!(report.confidence_coverage, 100.0);
        assert_eq!(
            report.allergens,
            vec!["gluten".to_string(), "milk".to_string()]
        );
        assert!(report.per_serving.kcal > 95.0 && report.per_serving.kcal < 130.0);

        let lf = suggest_substitutions(
            &doc,
            &report,
            &catalog,
            &subs,
            Some(SubstitutionGoal::LowerFat),
        );
        assert!(!lf.is_empty());
        assert_eq!(lf[0].matched_food_id, "nata_cocinar");
        assert!(lf[0].fact_summary_es.contains("grasa saturada"));

        let gf = suggest_substitutions(
            &doc,
            &report,
            &catalog,
            &subs,
            Some(SubstitutionGoal::GlutenFree),
        );
        assert_eq!(gf.len(), 1);
        assert_eq!(gf[0].matched_food_id, "harina_trigo");
    }

    #[test]
    fn resolve_all_foods_unions_disjoint_allergens_and_shadows_covered_subphrases() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());

        // 1. Frase compuesta propia del catálogo: "mantequilla de cacahuete" no debe arrastrar "milk"
        let pb = catalog.resolve_all_foods("2 cucharadas de mantequilla de cacahuete");
        let pb_ids: Vec<&str> = pb.iter().map(|f| f.food_id.as_str()).collect();
        assert_eq!(pb_ids, vec!["mantequilla_cacahuete"]);

        // 2. Dos alimentos distintos en el mismo texto: deben declararse ambos alérgenos
        let doc = RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Tostada con mantequilla y cacahuete".to_string(),
            author_note: None,
            servings_base: 1,
            prep_minutes: 5,
            cook_minutes: 0,
            difficulty: Difficulty::Easy,
            category: DishCategory::Starter,
            flavors: FlavorProfile::default(),
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: "tostada de pan con mantequilla y cacahuete".to_string(),
                canonical_food_id: None,
                quantity_value: Some(50.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(50.0),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Untar y servir.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        };

        let report = analyze_recipe_nutrition(&doc, &catalog).expect("nutrition ok");
        assert_eq!(
            report.allergens,
            vec![
                "gluten".to_string(),
                "milk".to_string(),
                "peanuts".to_string()
            ]
        );

        // 3. "harina fina de almendras" resuelve a harina_almendra sin añadir gluten de "harina"
        let almond_flour = catalog.resolve_all_foods("150 g de harina fina de almendras");
        assert_eq!(
            almond_flour
                .iter()
                .map(|f| f.food_id.as_str())
                .collect::<Vec<_>>(),
            vec!["harina_almendra"]
        );
    }

    #[test]
    fn optional_unidentified_ingredient_blocks_dietary_absence_flags_while_keeping_coverage() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let doc = RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Ensalada con ingrediente opcional desconocido".to_string(),
            author_note: None,
            servings_base: 2,
            prep_minutes: 5,
            cook_minutes: 0,
            difficulty: Difficulty::Easy,
            category: DishCategory::Starter,
            flavors: FlavorProfile::default(),
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "2 tomates".to_string(),
                    canonical_food_id: Some("tomate".to_string()),
                    quantity_value: Some(2.0),
                    quantity_unit: Some("unidad".to_string()),
                    normalized_grams: Some(280.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "200 g de ingrediente desconocido (opcional)".to_string(),
                    canonical_food_id: None,
                    quantity_value: Some(200.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(200.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: true,
                },
            ],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Mezclar todo.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        };

        let report = analyze_recipe_nutrition(&doc, &catalog).expect("nutrition ok");
        assert_eq!(report.confidence_coverage, 100.0);
        assert!(report.dietary_flags.is_empty());
    }

    #[test]
    fn piece_units_stay_below_per_unit_cap_for_whole_catalog() {
        let catalog = default_food_catalog();
        let caps = [
            ("diente", MAX_GRAMS_PER_DIENTE),
            ("sobre", MAX_GRAMS_PER_SOBRE),
            ("hoja", MAX_GRAMS_PER_HOJA),
            ("rama", MAX_GRAMS_PER_RAMA),
            ("rebanada", MAX_GRAMS_PER_REBANADA),
            ("loncha", MAX_GRAMS_PER_LONCHA),
        ];

        for entry in &catalog {
            for (unit, cap) in caps {
                let grams = convert_to_grams(1.0, Some(unit), Some(entry)).expect("convert ok");
                assert!(
                    grams <= cap,
                    "1 {unit} de '{}' dio {grams} g > máximo {cap} g",
                    entry.food_id
                );
            }
        }
    }

    #[test]
    fn umami_share_is_a_percentage() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let subs = default_culinary_substitutions();
        let doc = RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Lentejas estofadas".to_string(),
            author_note: None,
            servings_base: 4,
            prep_minutes: 10,
            cook_minutes: 40,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile::default(),
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "300 g de lentejas".to_string(),
                    canonical_food_id: Some("lentejas".to_string()),
                    quantity_value: Some(300.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(300.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "1 l de agua".to_string(),
                    canonical_food_id: Some("agua".to_string()),
                    quantity_value: Some(1.0),
                    quantity_unit: Some("l".to_string()),
                    normalized_grams: Some(1000.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "400 g de tomate triturado".to_string(),
                    canonical_food_id: Some("tomate_triturado".to_string()),
                    quantity_value: Some(400.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(400.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
            ],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Cocer 40 minutos.".to_string(),
                timer_seconds: Some(2400),
                temperature_celsius: None,
            }],
        };

        let report = analyze_recipe_nutrition(&doc, &catalog).expect("nutrition ok");
        let umami = suggest_substitutions(
            &doc,
            &report,
            &catalog,
            &subs,
            Some(SubstitutionGoal::BoostUmami),
        );
        assert!(!umami.is_empty());
        // Las sugerencias umami deben ordenarse por orden de regla en el catálogo:
        // tomate_triturado ("um_tomate_concentrado_setas") antes que agua ("um_agua_caldo_casero")
        assert_eq!(umami[0].matched_food_id, "tomate_triturado");
        assert_eq!(umami[1].matched_food_id, "agua");

        let all = suggest_substitutions(&doc, &report, &catalog, &subs, None);
        for s in umami.iter().chain(all.iter()) {
            assert!(
                s.nutrient_share_pct
                    .is_none_or(|p| (0.0..=100.0).contains(&p)),
                "{} -> {:?}",
                s.ingredient_display_text,
                s.nutrient_share_pct
            );
        }
    }

    #[test]
    fn resolve_food_and_all_foods_handle_spanish_es_plurals() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());

        assert_eq!(
            catalog
                .resolve_food("coliflores")
                .map(|e| e.food_id.as_str()),
            Some("coliflor")
        );
        assert_eq!(
            catalog.resolve_food("panes").map(|e| e.food_id.as_str()),
            Some("pan")
        );
        assert_eq!(
            catalog.resolve_food("tomates").map(|e| e.food_id.as_str()),
            Some("tomate")
        );
        assert_eq!(
            catalog
                .resolve_food("calabacines")
                .map(|e| e.food_id.as_str()),
            Some("calabacin")
        );
        assert_eq!(
            catalog.resolve_food("limones").map(|e| e.food_id.as_str()),
            Some("limon")
        );
        assert_eq!(
            catalog.resolve_food("nueces").map(|e| e.food_id.as_str()),
            Some("nueces")
        );

        let all = catalog.resolve_all_foods("2 coliflores y 3 panes");
        let ids: Vec<&str> = all.iter().map(|e| e.food_id.as_str()).collect();
        assert!(ids.contains(&"coliflor"), "ids: {:?}", ids);
        assert!(ids.contains(&"pan"), "ids: {:?}", ids);
    }

    #[test]
    fn nutrition_ring_fractions_cover_zero_half_and_above_reference() {
        use recetario_domain::{FlavorProfile, FlavorWeights};

        let catalog = FoodCatalogIndex::new(vec![
            FoodCatalogEntry {
                food_id: "agua_pura".to_string(),
                name_es: "Agua pura".to_string(),
                aliases_es: vec![],
                density_g_per_ml: 1.0,
                avg_unit_weight_g: None,
                culinary_role: CulinaryRole::Liquid,
                flavor_contribution: FlavorWeights::default(),
                kcal_100g: 0.0,
                protein_g: 0.0,
                carbs_g: 0.0,
                sugars_g: 0.0,
                fat_g: 0.0,
                saturated_fat_g: 0.0,
                fiber_g: 0.0,
                sodium_mg: 0.0,
                allergens: vec![],
                source: "test".to_string(),
                source_ref: "test:0".to_string(),
            },
            FoodCatalogEntry {
                food_id: "mezcla_mitad".to_string(),
                name_es: "Mezcla mitad".to_string(),
                aliases_es: vec![],
                density_g_per_ml: 1.0,
                avg_unit_weight_g: None,
                culinary_role: CulinaryRole::Protein,
                flavor_contribution: FlavorWeights::default(),
                kcal_100g: 462.5,
                protein_g: PROTEIN_RING_REF_G / 2.0,
                carbs_g: CARBS_RING_REF_G / 2.0,
                sugars_g: 0.0,
                fat_g: FAT_RING_REF_G / 2.0,
                saturated_fat_g: 0.0,
                fiber_g: 0.0,
                sodium_mg: 0.0,
                allergens: vec![],
                source: "test".to_string(),
                source_ref: "test:half".to_string(),
            },
            FoodCatalogEntry {
                food_id: "mezcla_exceso".to_string(),
                name_es: "Mezcla exceso".to_string(),
                aliases_es: vec![],
                density_g_per_ml: 1.0,
                avg_unit_weight_g: None,
                culinary_role: CulinaryRole::Protein,
                flavor_contribution: FlavorWeights::default(),
                kcal_100g: 900.0,
                protein_g: PROTEIN_RING_REF_G * 2.0,
                carbs_g: CARBS_RING_REF_G * 1.5,
                sugars_g: 0.0,
                fat_g: FAT_RING_REF_G * 3.0,
                saturated_fat_g: 0.0,
                fiber_g: 0.0,
                sodium_mg: 0.0,
                allergens: vec![],
                source: "test".to_string(),
                source_ref: "test:over".to_string(),
            },
        ]);

        let make_doc = |food_id: &str| RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Test anillo".to_string(),
            author_note: None,
            servings_base: 1,
            prep_minutes: 5,
            cook_minutes: 0,
            difficulty: Difficulty::Easy,
            category: DishCategory::Drink,
            flavors: FlavorProfile::default(),
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: format!("100 g de {food_id}"),
                canonical_food_id: Some(food_id.to_string()),
                quantity_value: Some(100.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(100.0),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Servir.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        };

        let zero = analyze_recipe_nutrition(&make_doc("agua_pura"), &catalog).expect("zero ok");
        assert_eq!(zero.protein_ring_fraction, 0.0);
        assert_eq!(zero.carbs_ring_fraction, 0.0);
        assert_eq!(zero.fat_ring_fraction, 0.0);

        let half = analyze_recipe_nutrition(&make_doc("mezcla_mitad"), &catalog).expect("half ok");
        assert!((half.protein_ring_fraction - 0.5).abs() < 1e-9);
        assert!((half.carbs_ring_fraction - 0.5).abs() < 1e-9);
        assert!((half.fat_ring_fraction - 0.5).abs() < 1e-9);

        let over = analyze_recipe_nutrition(&make_doc("mezcla_exceso"), &catalog).expect("over ok");
        assert_eq!(over.protein_ring_fraction, 1.0);
        assert_eq!(over.carbs_ring_fraction, 1.0);
        assert_eq!(over.fat_ring_fraction, 1.0);
    }
}
