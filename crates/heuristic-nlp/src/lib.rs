#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

mod dictation;
mod review;
mod written;

pub use dictation::{
    arrange_dictation, review_marks, tidy_dictation, ArrangedDictation, TidyDictation,
};
pub use review::{
    apply_suggestions, review_recipe, tidy_recipe, RecipeReview, Suggestion, SuggestionPlace,
};
pub use written::{build_written_recipe, WrittenField, WrittenRecipe};

use std::sync::OnceLock;

use recetario_domain::{
    fit_phase_minutes_to_total, new_uuid_v7, normalize_search_text, CulinaryRole, Difficulty,
    DishCategory, DomainError, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode, StepItem,
    RECIPE_SCHEMA_VERSION_V1,
};
use recetario_nutrition::{convert_to_grams, FoodCatalogIndex, MeasureUnit};
use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errores tipados y serializables del parser heurístico determinista de recetas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum HeuristicNlpError {
    #[error("el texto OCR de entrada está vacío o no contiene texto útil")]
    EmptyInput,

    #[error("no fue posible identificar ingredientes ni pasos válidos en el texto")]
    UnparseableRecipe,

    #[error("error de validación en el documento estructurado: {0}")]
    DomainValidation(#[from] DomainError),

    #[error("error interno compilando expresión regular estática: {0}")]
    RegexInit(String),
}

struct CompiledPatterns {
    servings_full: Regex,
    servings_prefix: Regex,
    servings_suffix: Regex,
    servings_words: Regex,
    step_numbered: Regex,
    inline_steps_split: Regex,
    temp_degrees: Regex,
    time_hour_fraction: Regex,
    time_quarter_hours: Regex,
    time_media_hora: Regex,
    time_una_hora: Regex,
    time_range_min: Regex,
    time_hours: Regex,
    time_minutes: Regex,
    time_seconds: Regex,
    trailing_qty: Regex,
    attached_qty_unit: Regex,
}

fn patterns() -> Result<&'static CompiledPatterns, HeuristicNlpError> {
    static CACHE: OnceLock<Result<CompiledPatterns, String>> = OnceLock::new();
    let res = CACHE.get_or_init(|| {
        let build = || -> Result<CompiledPatterns, regex::Error> {
            Ok(CompiledPatterns {
                servings_full: Regex::new(
                    r"(?i)\b(?:para|raciones|comensales|porciones)\s*:?\s*(\d{1,2})(?:\s*[-a]\s*\d{1,2})?\s*(?:personas|pers\.?|comensales|raciones|porciones|pax)\b",
                )?,
                servings_prefix: Regex::new(
                    r"(?i)\b(?:para|raciones|comensales|porciones|personas)\s*:?\s*(\d{1,2})\b",
                )?,
                servings_suffix: Regex::new(
                    r"(?i)\b(\d{1,2})(?:\s*[-a]\s*\d{1,2})?\s*(?:personas|pers\.?|comensales|raciones|porciones|pax)\b",
                )?,
                servings_words: Regex::new(
                    r"(?i)\b(?:para\s+)?(dos|tres|cuatro|cinco|seis|siete|ocho|diez|doce)\s+(?:personas|comensales|raciones)\b",
                )?,
                step_numbered: Regex::new(
                    r"(?i)^\s*(?:paso\s*)?(\d{1,2})\s*(?:[.)\-:]\s+(.+)|[.)](\p{L}.*))$",
                )?,
                inline_steps_split: Regex::new(
                    r"(?:^|\s+)\d{1,2}[.)]\s+",
                )?,
                temp_degrees: Regex::new(
                    r"(?i)\b(\d{2,3})\s*((?:º|°)\s*[cf]\b|o\s*[cf]\b|grados\s*(?:cent[ií]grados|celsius|fahrenheit|f\b)|[º°]|grados|f\b)",
                )?,
                time_hour_fraction: Regex::new(
                    r"(?i)\b(?:(\d+|una)\s+)?(?:horas?|hrs?|h)\s+(y\s+media|y\s+cuarto|menos\s+cuarto)\b",
                )?,
                time_quarter_hours: Regex::new(
                    r"(?i)\b(?:(\d+|un|uno|una|dos|tres|cuatro)\s+)?cuartos?\s+de\s+hora\b",
                )?,
                time_media_hora: Regex::new(
                    r"(?i)\bmedia\s+hora\b",
                )?,
                time_una_hora: Regex::new(
                    r"(?i)\buna\s+hora\b",
                )?,
                time_range_min: Regex::new(
                    r"(?i)\b(\d{1,3})\s*(?:[-–a]|y)\s*(\d{1,3})\s*(?:minutos?|mins?|min\.?)\b",
                )?,
                time_hours: Regex::new(
                    r"(?i)\b(\d+(?:[.,']\d+)?)\s*(?:horas?|hrs?|h)\b",
                )?,
                time_minutes: Regex::new(
                    r"(?i)\b(\d{1,3})\s*(?:minutos?|mins?|min\.?)\b",
                )?,
                time_seconds: Regex::new(
                    r"(?i)\b(\d{1,3})\s*(?:segundos?|segs?|seg\.?)\b",
                )?,
                trailing_qty: Regex::new(
                    r"^([A-Za-zÁÉÍÓÚÜÑáéíóúüñ\s]{2,35})\s*[:\-–]\s*(\d.*)$",
                )?,
                attached_qty_unit: Regex::new(
                    r"(?i)^(\d+(?:[.,']\d+)*|\d+\s*/\s*\d+)([a-zA-Z]+\.?)(?:\s+(.*))?$",
                )?,
            })
        };
        build().map_err(|e| e.to_string())
    });

    match res {
        Ok(compiled) => Ok(compiled),
        Err(msg) => Err(HeuristicNlpError::RegexInit(msg.clone())),
    }
}

const COOKING_VERB_PREFIXES: &[&str] = &[
    "pela",
    "pelar",
    "pelamos",
    "corta",
    "cortar",
    "cortamos",
    "pica",
    "picar",
    "picamos",
    "trocea",
    "trocear",
    "troceamos",
    "lava",
    "lavar",
    "lavamos",
    "sofrie",
    "sofreir",
    "sofreimos",
    "rehoga",
    "rehogar",
    "rehogamos",
    "pocha",
    "pochar",
    "pochamos",
    "dora",
    "dorar",
    "doramos",
    "frie",
    "freir",
    "freimos",
    "cuece",
    "cocer",
    "cocemos",
    "cocina",
    "cocinar",
    "cocinamos",
    "hierve",
    "hervir",
    "hervimos",
    "hornea",
    "hornear",
    "horneamos",
    "precalienta",
    "precalentar",
    "precalentamos",
    "calienta",
    "calentar",
    "calentamos",
    "anade",
    "anadir",
    "anadimos",
    "agrega",
    "agregar",
    "agregamos",
    "incorpora",
    "incorporar",
    "incorporamos",
    "mezcla",
    "mezclar",
    "mezclamos",
    "bate",
    "batir",
    "batimos",
    "monta",
    "montar",
    "montamos",
    "amasa",
    "amasar",
    "amasamos",
    "tritura",
    "triturar",
    "trituramos",
    "vierte",
    "verter",
    "vertemos",
    "coloca",
    "colocar",
    "colocamos",
    "pon",
    "poner",
    "ponemos",
    "echa",
    "echar",
    "echamos",
    "deja",
    "dejar",
    "dejamos",
    "reposa",
    "reposar",
    "sirve",
    "servir",
    "servimos",
    "emplata",
    "emplatar",
    "escurre",
    "escurrir",
    "escurrimos",
    "sazona",
    "sazonar",
    "salpimienta",
    "salpimentar",
    "remueve",
    "remover",
    "removemos",
    "tapa",
    "tapar",
    "tapamos",
    "retira",
    "retirar",
    "retiramos",
    "reserva",
    "reservar",
    "reservamos",
    "asa",
    "asar",
    "asamos",
    "gratina",
    "gratinar",
    "enfriar",
    "reboza",
    "rebozar",
    "empanar",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseSection {
    Header,
    Ingredients,
    Steps,
}

/// Parsea texto OCR sucio o manuscrito de una receta en español (sin LLM) y devuelve un `RecipeDocV1` validado.
pub fn parse_ocr_recipe(
    raw_ocr_text: &str,
    catalog: &FoodCatalogIndex,
) -> Result<RecipeDocV1, HeuristicNlpError> {
    let cleaned_text = clean_ocr_artifacts(raw_ocr_text);
    if cleaned_text.trim().is_empty() {
        return Err(HeuristicNlpError::EmptyInput);
    }

    let pat = patterns()?;
    let servings_base = extract_servings(&cleaned_text, pat).unwrap_or(4);

    let mut title: Option<String> = None;
    let mut author_notes: Vec<String> = Vec::new();
    let mut raw_ingredient_lines: Vec<String> = Vec::new();
    let mut raw_step_lines: Vec<String> = Vec::new();
    let mut section = ParseSection::Header;

    for raw_line in cleaned_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || is_ocr_noise_line(line) {
            continue;
        }

        // 1. Notas familiares ("Truco:", "El toque de la abuela:", "Nota:")
        if let Some(note) = extract_author_note_line(line) {
            if !note.is_empty() {
                author_notes.push(note);
            }
            continue;
        }

        // 2. Cabeceras explícitas de sección ("Ingredientes:", "Preparación:", etc.)
        if let Some((detected_section, trailing)) = detect_section_header(line) {
            section = detected_section;
            if !trailing.is_empty() {
                match section {
                    ParseSection::Ingredients => {
                        raw_ingredient_lines.extend(split_inline_ingredients(&trailing));
                    }
                    ParseSection::Steps => {
                        raw_step_lines.push(trailing);
                    }
                    ParseSection::Header => {}
                }
            }
            continue;
        }

        // 3. Línea exclusivamente de comensales ("Para 4 personas") — nunca descartar dentro de pasos
        if section != ParseSection::Steps && is_servings_only_line(line, pat) {
            continue;
        }

        // 4. Título si aún estamos en cabecera y la línea no parece directamente un ingrediente o paso
        if title.is_none()
            && section == ParseSection::Header
            && !looks_like_numbered_step(line, pat)
            && !starts_with_cooking_verb(line)
            && !looks_like_clear_ingredient(line, catalog, pat)
        {
            let cleaned_title = clean_recipe_title(line, pat);
            if !cleaned_title.is_empty() {
                title = Some(cleaned_title);
                continue;
            }
        }

        // 5. Clasificación de la línea según sección activa y señales léxicas
        match section {
            ParseSection::Ingredients => {
                if looks_like_numbered_step(line, pat)
                    || (starts_with_cooking_verb(line) && line.split_whitespace().count() >= 6)
                {
                    section = ParseSection::Steps;
                    raw_step_lines.push(line.to_string());
                } else if is_ingredient_subsection_header(line, catalog, pat) {
                    // `RecipeDocV1` no modela subsecciones de ingredientes sin migración de esquema;
                    // se descarta la cabecera para no emitirla como ingrediente sin alimento.
                    continue;
                } else {
                    raw_ingredient_lines.extend(split_inline_ingredients(line));
                }
            }
            ParseSection::Steps => {
                raw_step_lines.push(line.to_string());
            }
            ParseSection::Header => {
                if looks_like_numbered_step(line, pat) || starts_with_cooking_verb(line) {
                    section = ParseSection::Steps;
                    raw_step_lines.push(line.to_string());
                } else if is_ingredient_subsection_header(line, catalog, pat) {
                    // Subsección detectada antes de los ingredientes: activar sección y descartar cabecera.
                    section = ParseSection::Ingredients;
                    continue;
                } else if looks_like_clear_ingredient(line, catalog, pat) {
                    raw_ingredient_lines.extend(split_inline_ingredients(line));
                } else if line.split_whitespace().count() >= 7 {
                    raw_step_lines.push(line.to_string());
                } else {
                    raw_ingredient_lines.extend(split_inline_ingredients(line));
                }
            }
        }
    }

    let mut ingredients = Vec::new();
    for raw_ing in &raw_ingredient_lines {
        for item in parse_ingredient_entry(raw_ing, catalog, pat) {
            ingredients.push(item);
        }
    }

    // Fallback: si una receta manuscrita ultra-breve tenía pasos pero ningún ingrediente separado,
    // intentar rescatar alimentos mencionados en el texto
    if ingredients.is_empty() && !raw_step_lines.is_empty() {
        ingredients = rescue_ingredients_from_prose(&cleaned_text, catalog);
    }

    let merged_step_lines = merge_step_continuation_lines(&raw_step_lines, pat);
    let steps = build_steps(&merged_step_lines, pat);

    if ingredients.is_empty() && steps.is_empty() {
        return Err(HeuristicNlpError::UnparseableRecipe);
    }

    // Garantizar que siempre haya al menos 1 ingrediente y 1 paso válidos para `RecipeDocV1`
    if ingredients.is_empty() {
        return Err(HeuristicNlpError::UnparseableRecipe);
    }
    let final_steps = if steps.is_empty() {
        vec![StepItem {
            step_number: 1,
            instruction: "Mezclar y cocinar los ingredientes según costumbre familiar.".to_string(),
            timer_seconds: None,
            temperature_celsius: None,
        }]
    } else {
        steps
    };

    let final_title = title.unwrap_or_else(|| synthesize_fallback_title(&ingredients, catalog));
    let author_note = if author_notes.is_empty() {
        None
    } else {
        Some(author_notes.join(" "))
    };

    let flavors = infer_flavor_profile(&ingredients, catalog);
    let category = infer_dish_category(&final_title, &ingredients, &final_steps, catalog);
    let (prep_minutes, cook_minutes) = estimate_prep_and_cook_minutes(&ingredients, &final_steps);
    let difficulty = infer_difficulty(
        &ingredients,
        &final_steps,
        prep_minutes.saturating_add(cook_minutes),
    );

    let doc = RecipeDocV1 {
        schema_version: RECIPE_SCHEMA_VERSION_V1,
        id: new_uuid_v7(),
        title: final_title,
        author_note,
        servings_base,
        prep_minutes,
        cook_minutes,
        difficulty,
        category,
        flavors,
        ingredients,
        steps: final_steps,
    };

    doc.validate()?;
    Ok(doc)
}

/// Limpia errores frecuentes de OCR en español (fracciones `l/2`, `I/2`, símbolos, saltos de línea).
fn clean_ocr_artifacts(raw: &str) -> String {
    let mut s = raw.replace("\r\n", "\n").replace('\r', "\n");
    // Fracciones OCR mal leídas: l/2, I/2, | / 2 -> 1/2
    for (bad, good) in [
        ("l/2", "1/2"),
        ("I/2", "1/2"),
        ("l/4", "1/4"),
        ("I/4", "1/4"),
        ("½", " 1/2 "),
        ("¼", " 1/4 "),
        ("¾", " 3/4 "),
        ("⅓", " 1/3 "),
        ("⅔", " 2/3 "),
        ("\u{00A0}", " "),
    ] {
        s = s.replace(bad, good);
    }

    s.lines()
        .map(|line| {
            let mut collapsed = String::with_capacity(line.len());
            let mut prev_space = false;
            for ch in line.trim().chars() {
                if ch.is_whitespace() {
                    if !prev_space {
                        collapsed.push(' ');
                        prev_space = true;
                    }
                } else {
                    collapsed.push(ch);
                    prev_space = false;
                }
            }
            restore_misread_one(collapsed)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Un "1" escrito a mano se lee a menudo como `(`, `I`, `l` o `|`: "( litro de leche", "Irama de canela".
/// Sin corregirlo, ese ingrediente se queda sin cantidad y no cambia con el número de personas.
fn restore_misread_one(line: String) -> String {
    const COUNTED: [&str; 27] = [
        "litro",
        "kilo",
        "kg",
        "rama",
        "ramita",
        "vaso",
        "taza",
        "cucharada",
        "cucharadita",
        "pizca",
        "diente",
        "hoja",
        "cebolla",
        "zanahoria",
        "huevo",
        "limon",
        "pimiento",
        "tomate",
        "puerro",
        "cabeza",
        "manojo",
        "lata",
        "sobre",
        "barra",
        "trozo",
        "puñado",
        "chorizo",
    ];
    let Some(rest) = line.strip_prefix(['(', 'I', 'l', '|', '!']) else {
        return line;
    };
    let word = normalize_search_text(rest.split_whitespace().next().unwrap_or_default());
    if COUNTED
        .iter()
        .any(|name| normalize_search_text(name) == word)
    {
        format!("1 {}", rest.trim_start())
    } else {
        line
    }
}

fn is_ocr_noise_line(line: &str) -> bool {
    let trimmed = line
        .trim_matches(|c: char| matches!(c, '=' | '-' | '_' | '*' | '~' | '#' | '·' | '•' | ' '));
    if trimmed.is_empty() {
        return true;
    }
    let norm = normalize_search_text(trimmed);
    if norm.starts_with("pag ") || norm.starts_with("pagina ") {
        let rest = norm
            .trim_start_matches("pagina ")
            .trim_start_matches("pag ");
        if rest.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    // Solo dígitos sueltos (número de página escaneada)
    trimmed.chars().all(|c| c.is_ascii_digit())
}

fn extract_author_note_line(line: &str) -> Option<String> {
    let prefixes = [
        "nota",
        "nota de la abuela",
        "truco",
        "truco de la abuela",
        "el toque de la abuela",
        "toque de la abuela",
        "consejo",
        "secreto",
        "observaciones",
        "pd",
        "p.d.",
    ];
    let stripped = strip_leading_bullet(line);
    let (head, tail) = stripped.split_once(':')?;
    let head_lower = head.trim().to_lowercase();
    if prefixes.contains(&head_lower.as_str()) {
        Some(tail.trim().to_string())
    } else {
        None
    }
}

/// Al leer una foto se pierde o cambia alguna letra ("Preparació:"). Una línea de una sola palabra larga
/// que se diferencia en una o dos letras de una cabecera es esa cabecera.
fn is_misread_header(norm_line: &str, header: &str) -> bool {
    let word = norm_line.trim_end_matches(|c: char| !c.is_alphanumeric());
    if header.len() < 11 || header.contains(' ') || word.contains(char::is_whitespace) {
        return false;
    }
    let target: Vec<char> = header.chars().collect();
    let mut row: Vec<usize> = (0..=target.len()).collect();
    for (i, a) in word.chars().enumerate() {
        let mut next = vec![i + 1];
        for (j, b) in target.iter().enumerate() {
            let change = row[j] + usize::from(a != *b);
            next.push(change.min(row[j + 1] + 1).min(next[j] + 1));
        }
        row = next;
    }
    row.last().is_some_and(|distance| *distance <= 2)
}

fn detect_section_header(line: &str) -> Option<(ParseSection, String)> {
    let stripped = strip_leading_bullet(line);
    let norm = normalize_search_text(stripped);

    let ing_headers = [
        "ingredientes",
        "ingrediente",
        "que necesitamos",
        "lista de ingredientes",
        "para la masa",
        "para el sofrito",
        "para el relleno",
        "para la salsa",
    ];
    let step_headers = [
        "preparacion",
        "elaboracion",
        "pasos",
        "instrucciones",
        "modo de preparacion",
        "modo de elaboracion",
        "modo de hacerlo",
        "como hacerlo",
        "procedimiento",
    ];

    for h in ing_headers {
        if norm == h {
            return Some((ParseSection::Ingredients, String::new()));
        }
        if let Some((left, right)) = stripped.split_once(':') {
            if normalize_search_text(left).starts_with(h) && left.split_whitespace().count() <= 5 {
                return Some((ParseSection::Ingredients, right.trim().to_string()));
            }
        }
    }

    let misread = |h: &str| is_misread_header(&norm, h);
    if step_headers.into_iter().any(misread) {
        return Some((ParseSection::Steps, String::new()));
    }
    if ing_headers.into_iter().any(misread) {
        return Some((ParseSection::Ingredients, String::new()));
    }

    for h in step_headers {
        if norm == h {
            return Some((ParseSection::Steps, String::new()));
        }
        if let Some((left, right)) = stripped.split_once(':') {
            if normalize_search_text(left).starts_with(h) && left.split_whitespace().count() <= 5 {
                return Some((ParseSection::Steps, right.trim().to_string()));
            }
        }
    }

    None
}

fn extract_servings_in_line(line: &str, pat: &CompiledPatterns) -> Option<u8> {
    let parse_clamped = |s: &str| -> Option<u8> {
        let v: u8 = s.parse().ok()?;
        if (1..=100).contains(&v) {
            Some(v)
        } else {
            None
        }
    };

    if let Some(cap) = pat.servings_suffix.captures(line) {
        if let Some(m) = cap.get(1) {
            if let Some(v) = parse_clamped(m.as_str()) {
                return Some(v);
            }
        }
    }
    if let Some(cap) = pat.servings_prefix.captures(line) {
        if let Some(m) = cap.get(1) {
            if let Some(v) = parse_clamped(m.as_str()) {
                return Some(v);
            }
        }
    }
    let norm = normalize_search_text(line);
    if let Some(cap) = pat.servings_words.captures(&norm) {
        if let Some(m) = cap.get(1) {
            let val = match m.as_str() {
                "dos" => 2,
                "tres" => 3,
                "cuatro" => 4,
                "cinco" => 5,
                "seis" => 6,
                "siete" => 7,
                "ocho" => 8,
                "diez" => 10,
                "doce" => 12,
                _ => return None,
            };
            return Some(val);
        }
    }
    None
}

fn extract_servings(text: &str, pat: &CompiledPatterns) -> Option<u8> {
    for line in text.lines() {
        if let Some(v) = extract_servings_in_line(line, pat) {
            return Some(v);
        }
    }
    None
}

fn is_servings_only_line(line: &str, pat: &CompiledPatterns) -> bool {
    if extract_servings_in_line(line, pat).is_none() {
        return false;
    }
    let cleaned = pat.servings_full.replace_all(line, " ");
    let cleaned = pat.servings_suffix.replace_all(&cleaned, " ");
    let cleaned = pat.servings_prefix.replace_all(&cleaned, " ");
    let norm = normalize_search_text(&cleaned);
    let cleaned_words = pat.servings_words.replace_all(&norm, " ");
    !cleaned_words.chars().any(|c| c.is_alphabetic())
}

fn clean_recipe_title(line: &str, pat: &CompiledPatterns) -> String {
    let mut s = strip_leading_bullet(line)
        .trim_matches(|c: char| matches!(c, '=' | '*' | '#' | '-' | '~' | ' '))
        .to_string();

    // Eliminar prefijo "Receta:" o "Receta de "
    if s.get(..7)
        .is_some_and(|head| head.eq_ignore_ascii_case("receta:"))
    {
        if let Some(rest) = s.get(7..) {
            s = rest.trim().to_string();
        }
    } else if s
        .get(..10)
        .is_some_and(|head| head.eq_ignore_ascii_case("receta de "))
        && s.split_whitespace().count() >= 4
    {
        if let Some(rest) = s.get(10..) {
            s = rest.trim().to_string();
        }
    }

    // Quitar sufijo entre paréntesis de raciones: "Paella valenciana (4 personas)" -> "Paella valenciana"
    if let Some(open_idx) = s.rfind('(') {
        let tail = &s[open_idx..];
        if extract_servings(tail, pat).is_some() {
            s = s[..open_idx].trim().to_string();
        }
    }

    s.trim_end_matches(':').trim().to_string()
}

fn strip_leading_bullet(line: &str) -> &str {
    let trimmed = line.trim();
    for prefix in ["• ", "· ", "- ", "* ", "— ", "– ", "> "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.trim();
        }
    }
    if let Some(rest) = trimmed.strip_prefix(['•', '·', '*']) {
        return rest.trim();
    }
    trimmed
}

fn looks_like_numbered_step(line: &str, pat: &CompiledPatterns) -> bool {
    pat.step_numbered.is_match(line)
}

fn starts_with_cooking_verb(line: &str) -> bool {
    let stripped = strip_leading_bullet(line);
    let first_word = stripped
        .split_whitespace()
        .next()
        .map(normalize_search_text)
        .unwrap_or_default();
    if first_word.is_empty() {
        return false;
    }
    COOKING_VERB_PREFIXES.contains(&first_word.as_str())
}

fn is_ingredient_subsection_header(
    line: &str,
    catalog: &FoodCatalogIndex,
    pat: &CompiledPatterns,
) -> bool {
    let stripped = strip_leading_bullet(line).trim();
    if stripped.is_empty() {
        return false;
    }

    let norm = normalize_search_text(stripped.trim_end_matches(':').trim());
    for prefix in ["para el ", "para la ", "para los ", "para las "] {
        if let Some(rest) = norm.strip_prefix(prefix) {
            let word_count = rest.split_whitespace().count();
            if (1..=2).contains(&word_count) && !rest.chars().any(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }

    if let Some(without_colon) = stripped.strip_suffix(':') {
        let head = without_colon.trim();
        if head.is_empty() {
            return true;
        }
        let has_digit = head.chars().any(|c| c.is_ascii_digit());
        let (qty, _, _) = extract_quantity_and_unit(head, pat);
        if qty.is_none() && !has_digit && catalog.resolve_food(head).is_none() {
            return true;
        }
    }

    false
}

fn looks_like_clear_ingredient(
    line: &str,
    catalog: &FoodCatalogIndex,
    pat: &CompiledPatterns,
) -> bool {
    let stripped = strip_leading_bullet(line);
    let has_bullet = stripped.len() < line.trim().len();
    if starts_with_cooking_verb(stripped) {
        return false;
    }
    if stripped.split_whitespace().count() > 14 {
        return false;
    }
    let first_char = stripped.chars().next().unwrap_or(' ');
    if first_char.is_ascii_digit() {
        return true;
    }
    if pat.trailing_qty.is_match(stripped) {
        return true;
    }
    let norm = normalize_search_text(stripped);
    for prefix in [
        "un ",
        "una ",
        "medio ",
        "media ",
        "unas ",
        "unos ",
        "dos ",
        "tres ",
        "cuatro ",
        "sal ",
        "pimienta",
        "aceite",
        "aove",
        "agua",
        "perejil",
        "abundante ",
    ] {
        if norm.starts_with(prefix) {
            return true;
        }
    }
    has_bullet && catalog.resolve_food(stripped).is_some()
}

/// Divide listas de ingredientes separadas por `;` o por `,` sin romper decimales españoles (`1,5 kg`).
fn split_inline_ingredients(line: &str) -> Vec<String> {
    let stripped = strip_leading_bullet(line);
    if stripped.contains(';') {
        return stripped
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
    }

    // Dividir por coma solo si el segmento siguiente empieza claramente por otro ingrediente con cantidad
    // (evitando romper "1,5 kg" o "tomate, pelado y picado")
    let bytes = stripped.as_bytes();
    let mut parts = Vec::new();
    let mut last = 0;

    for (i, &b) in bytes.iter().enumerate() {
        if b == b',' {
            let prev_is_digit = i > 0 && bytes[i - 1].is_ascii_digit();
            let next_is_digit = i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
            if prev_is_digit && next_is_digit {
                // Decimal español como "1,5"
                continue;
            }
            let after = stripped[i + 1..].trim_start();
            let after_norm = normalize_search_text(after);
            let starts_new_qty = after.chars().next().is_some_and(|c| c.is_ascii_digit())
                || after_norm.starts_with("sal ")
                || after_norm == "sal"
                || after_norm.starts_with("una pizca")
                || after_norm.starts_with("un chorrito")
                || after_norm.starts_with("1/");
            if starts_new_qty {
                let seg = stripped[last..i].trim();
                if !seg.is_empty() {
                    parts.push(seg.to_string());
                }
                last = i + 1;
            }
        }
    }
    let tail = stripped[last..].trim();
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    parts
}

/// Parsea una entrada individual de ingrediente (pudiendo desdoblar compuestos clásicos como `"Sal y pimienta"`).
fn parse_ingredient_entry(
    raw_line: &str,
    catalog: &FoodCatalogIndex,
    pat: &CompiledPatterns,
) -> Vec<IngredientItem> {
    let display = strip_leading_bullet(raw_line)
        .trim_end_matches('.')
        .trim()
        .to_string();
    if display.is_empty() {
        return Vec::new();
    }

    let norm_full = normalize_search_text(&display);

    // Desdoblar línea compuesta muy habitual: "Sal y pimienta (al gusto)"
    if matches!(
        norm_full.as_str(),
        "sal y pimienta"
            | "sal y pimienta al gusto"
            | "sal y pimienta negra"
            | "sal y pimienta negra recien molida"
            | "sal pimienta"
    ) {
        return vec![
            build_single_ingredient("Sal al gusto", catalog, pat),
            build_single_ingredient("Pimienta negra al gusto", catalog, pat),
        ];
    }

    vec![build_single_ingredient(&display, catalog, pat)]
}

fn build_single_ingredient(
    display: &str,
    catalog: &FoodCatalogIndex,
    pat: &CompiledPatterns,
) -> IngredientItem {
    let norm_full = normalize_search_text(display);
    let optional = norm_full.contains("opcional");
    let is_frying_bath = (norm_full.contains("para freir")
        || norm_full.contains("abundante aceite")
        || norm_full.contains("aceite para fritura"))
        && !norm_full.contains("sofreir");

    // Soportar formato invertido: "Patatas: 600 g" o "Harina - 250 gr"
    let working_line = if let Some(cap) = pat.trailing_qty.captures(display) {
        let name_part = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let qty_part = cap.get(2).map(|m| m.as_str().trim()).unwrap_or("");
        format!("{qty_part} de {name_part}")
    } else {
        display.to_string()
    };

    let (mut qty, mut unit, remainder) = extract_quantity_and_unit(&working_line, pat);

    let food = catalog
        .resolve_food(&remainder)
        .or_else(|| catalog.resolve_food(display));

    // Reglas deterministas para líneas sin número explícito ("Sal al gusto", "Abundante AOVE para freír", "Perejil fresco")
    if qty.is_none() {
        if is_frying_bath {
            qty = Some(250.0);
            unit = Some(MeasureUnit::Milliliter);
        } else if let Some(entry) = food {
            if entry.culinary_role == CulinaryRole::Spice {
                qty = Some(1.0);
                unit = match entry.food_id.as_str() {
                    "laurel" => Some(MeasureUnit::Hoja),
                    "perejil" | "cilantro" | "romero" | "tomillo" | "albahaca" => {
                        if norm_full.contains("pizca") {
                            Some(MeasureUnit::Pizca)
                        } else {
                            Some(MeasureUnit::Rama)
                        }
                    }
                    _ => Some(MeasureUnit::Pizca),
                };
            } else if is_frying_or_splash_fat(entry, &norm_full) {
                qty = Some(1.0);
                unit = Some(MeasureUnit::Chorrito);
            } else if entry.avg_unit_weight_g.is_some() {
                qty = Some(1.0);
                unit = Some(MeasureUnit::Unidad);
            }
        }
    }

    let unit_str = unit.map(|u| u.canonical_str().to_string());
    let normalized_grams = qty.and_then(|q| convert_to_grams(q, unit_str.as_deref(), food).ok());

    let scaling_mode = determine_scaling_mode(food, is_frying_bath);

    IngredientItem {
        id: new_uuid_v7(),
        display_text: display.to_string(),
        canonical_food_id: food.map(|f| f.food_id.clone()),
        quantity_value: qty,
        quantity_unit: unit_str,
        normalized_grams,
        scaling_mode,
        optional,
    }
}

fn is_frying_or_splash_fat(entry: &recetario_domain::FoodCatalogEntry, norm_full: &str) -> bool {
    entry.culinary_role == CulinaryRole::Fat
        && (norm_full.contains("chorrito")
            || norm_full.contains("aceite")
            || norm_full.contains("aove"))
}

fn determine_scaling_mode(
    food: Option<&recetario_domain::FoodCatalogEntry>,
    is_frying_bath: bool,
) -> ScalingMode {
    if is_frying_bath {
        return ScalingMode::FixedFrying;
    }
    if let Some(entry) = food {
        if matches!(
            entry.food_id.as_str(),
            "levadura_quimica" | "levadura_fresca" | "bicarbonato"
        ) {
            return ScalingMode::Leavening;
        }
        if entry.culinary_role == CulinaryRole::Spice {
            return ScalingMode::SublinearSpice;
        }
    }
    ScalingMode::Linear
}

/// Extrae `(cantidad, unidad_canónica, resto_del_ingrediente)` al inicio de una línea.
fn extract_quantity_and_unit(
    line: &str,
    pat: &CompiledPatterns,
) -> (Option<f64>, Option<MeasureUnit>, String) {
    let trimmed = line.trim();

    // Caso 1: Cantidad pegada a la unidad sin espacio ("250g de harina", "2cdas AOVE", "1/2l leche")
    if let Some(cap) = pat.attached_qty_unit.captures(trimmed) {
        let num_raw = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let unit_raw = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let tail = cap.get(3).map(|m| m.as_str()).unwrap_or("");
        if let (Some(q), Some(u)) = (
            parse_spanish_number_token(num_raw),
            MeasureUnit::parse_spanish(unit_raw),
        ) {
            let tail_tokens: Vec<&str> = tail.split_whitespace().collect();
            let (extra_qty, extra_consumed) = consume_trailing_unit_fraction(&tail_tokens);
            let remainder = strip_leading_preposition(&tail_tokens[extra_consumed..].join(" "));
            return (Some(q + extra_qty), Some(u), remainder);
        }
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.is_empty() {
        return (None, None, String::new());
    }

    let (qty, consumed) = parse_leading_quantity(&tokens);
    let rest_tokens = &tokens[consumed..];

    let (unit, unit_consumed) = {
        let direct = parse_leading_unit(rest_tokens);
        if direct.0.is_some() {
            direct
        } else if qty.is_some()
            && rest_tokens.len() >= 2
            && normalize_search_text(rest_tokens[0]) == "de"
        {
            let after_de = parse_leading_unit(&rest_tokens[1..]);
            if after_de.0.is_some() {
                (after_de.0, after_de.1 + 1)
            } else {
                (None, 0)
            }
        } else {
            (None, 0)
        }
    };
    let mut final_qty = qty;
    // Si encontró unidad sin número delante ("pizca de sal", "chorrito de AOVE", "vaso de agua")
    if final_qty.is_none() && unit.is_some() {
        final_qty = Some(1.0);
    }

    let mut food_tokens = &rest_tokens[unit_consumed..];
    if unit.is_some() {
        let (extra_qty, extra_consumed) = consume_trailing_unit_fraction(food_tokens);
        if extra_consumed > 0 {
            if let Some(q) = final_qty.as_mut() {
                *q += extra_qty;
            }
            food_tokens = &food_tokens[extra_consumed..];
        }
    }
    let remainder = strip_leading_preposition(&food_tokens.join(" "));

    (final_qty, unit, remainder)
}

fn consume_trailing_unit_fraction(tokens: &[&str]) -> (f64, usize) {
    if tokens.len() >= 2 && normalize_search_text(tokens[0]) == "y" {
        let second = normalize_search_text(tokens[1]);
        match second.as_str() {
            "medio" | "media" => return (0.5, 2),
            "cuarto" => return (0.25, 2),
            "un" if tokens.len() >= 3 && normalize_search_text(tokens[2]) == "cuarto" => {
                return (0.25, 3);
            }
            _ => {}
        }
    }
    (0.0, 0)
}

fn parse_leading_quantity(tokens: &[&str]) -> (Option<f64>, usize) {
    if tokens.is_empty() {
        return (None, 0);
    }

    let first_norm = normalize_search_text(tokens[0]);

    // Expresiones multi-palabra ("un par de", "media docena", "una docena", "1 y 1/2", "2 y media")
    if tokens.len() >= 3 {
        let second_norm = normalize_search_text(tokens[1]);
        let third_norm = normalize_search_text(tokens[2]);

        if first_norm == "un" && second_norm == "par" && third_norm == "de" {
            return (Some(2.0), 3);
        }
        if let Some(whole) = parse_spanish_number_token(tokens[0]) {
            if second_norm == "y" {
                if third_norm == "medio" || third_norm == "media" {
                    return (Some(whole + 0.5), 3);
                }
                if let Some(frac) = parse_spanish_number_token(tokens[2]) {
                    if frac < 1.0 {
                        return (Some(whole + frac), 3);
                    }
                }
            }
        }
    }

    if tokens.len() >= 2 {
        let second_norm = normalize_search_text(tokens[1]);
        if first_norm == "media" && second_norm == "docena" {
            return (Some(6.0), 2);
        }
        if (first_norm == "una" || first_norm == "1") && second_norm == "docena" {
            return (Some(12.0), 2);
        }
        if first_norm == "un" && second_norm == "cuarto" {
            return (Some(0.25), 2);
        }
        if first_norm == "tres" && second_norm == "cuartos" {
            return (Some(0.75), 2);
        }
        if first_norm == "un" && second_norm == "tercio" {
            return (Some(1.0 / 3.0), 2);
        }
        if first_norm == "dos" && second_norm == "tercios" {
            return (Some(2.0 / 3.0), 2);
        }
        // Número mixto sin "y": "1 1/2 vasos"
        if let (Some(whole), Some(frac)) = (
            parse_spanish_number_token(tokens[0]),
            parse_spanish_number_token(tokens[1]),
        ) {
            if tokens[1].contains('/') && frac < 1.0 {
                return (Some(whole + frac), 2);
            }
        }
    }

    if let Some(n) = parse_spanish_number_token(tokens[0]) {
        return (Some(n), 1);
    }

    let word_qty = match first_norm.as_str() {
        "un" | "una" | "uno" => Some(1.0),
        "medio" | "media" => Some(0.5),
        "dos" => Some(2.0),
        "tres" => Some(3.0),
        "cuatro" => Some(4.0),
        "cinco" => Some(5.0),
        "seis" => Some(6.0),
        "ocho" => Some(8.0),
        "diez" => Some(10.0),
        "doce" => Some(12.0),
        "unas" | "unos" => Some(3.0),
        _ => None,
    };

    if let Some(q) = word_qty {
        (Some(q), 1)
    } else {
        (None, 0)
    }
}

fn parse_spanish_number_token(raw: &str) -> Option<f64> {
    let clean = raw.trim().trim_matches(|c: char| matches!(c, '(' | ')'));
    if clean.is_empty() {
        return None;
    }

    // Rango numérico en ingrediente ("2-3 dientes de ajo") -> punto medio o límite superior; usamos primero/superior determinista
    if let Some((a, b)) = clean.split_once('-') {
        if let (Ok(va), Ok(vb)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
            if va.is_finite() && vb.is_finite() && va > 0.0 && vb >= va {
                return Some(vb);
            }
        }
    }

    // Fracción "1/2", "3/4"
    if let Some((num_s, den_s)) = clean.split_once('/') {
        let num: f64 = num_s.trim().parse().ok()?;
        let den: f64 = den_s.trim().parse().ok()?;
        if num.is_finite() && den.is_finite() && den > 0.0 && num > 0.0 {
            let ratio = num / den;
            if ratio.is_finite() {
                return Some(ratio);
            }
        }
        return None;
    }

    // Separador de miles español ("1.500", "1.250,5") o decimal con coma/apóstrofo ("1,5", "1'5")
    let normalized = if is_thousands_separated_spanish(clean) {
        clean.replace('.', "").replace([',', '\''], ".")
    } else {
        clean.replace([',', '\''], ".")
    };
    let val: f64 = normalized.parse().ok()?;
    if val.is_finite() && val > 0.0 {
        Some(val)
    } else {
        None
    }
}

fn is_thousands_separated_spanish(s: &str) -> bool {
    let int_part = match s.split_once([',', '\'']) {
        Some((i, f)) => {
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            i
        }
        None => s,
    };
    let mut groups = int_part.split('.');
    let Some(first) = groups.next() else {
        return false;
    };
    if !(1..=3).contains(&first.len())
        || !first.bytes().all(|b| b.is_ascii_digit())
        || first.starts_with('0')
    {
        return false;
    }
    let rest: Vec<&str> = groups.collect();
    !rest.is_empty()
        && rest
            .iter()
            .all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_leading_unit(tokens: &[&str]) -> (Option<MeasureUnit>, usize) {
    if tokens.is_empty() {
        return (None, 0);
    }

    // Probar unidades compuestas de 3 y 2 palabras primero ("cucharadita de postre", "cucharadas soperas")
    // Nota: no consumir "vaso de agua" como unidad de 3 palabras si "agua" es el propio ingrediente
    for span in [3_usize, 2_usize] {
        if tokens.len() >= span {
            let candidate = tokens[..span].join(" ");
            let cand_norm = normalize_search_text(&candidate);
            if matches!(
                cand_norm.as_str(),
                "vaso de agua" | "vasos de agua" | "vaso de vino"
            ) && tokens.len() == span
            {
                // "1 vaso de agua" -> la unidad es "vaso" (1 palabra) y el ingrediente es "agua"!
                continue;
            }
            if let Some(u) = MeasureUnit::parse_spanish(&candidate) {
                return (Some(u), span);
            }
        }
    }

    // Abreviaturas con barra ("c/s", "c/p", "c/c")
    let first_lower = tokens[0].trim_matches('.').to_lowercase();
    match first_lower.as_str() {
        "c/s" => return (Some(MeasureUnit::Cucharada), 1),
        "c/p" | "c/c" => return (Some(MeasureUnit::Cucharadita), 1),
        _ => {}
    }

    if let Some(u) = MeasureUnit::parse_spanish(tokens[0]) {
        return (Some(u), 1);
    }

    (None, 0)
}

fn strip_leading_preposition(s: &str) -> String {
    let current = s.trim();
    for prep in ["de ", "del ", "d'"] {
        if current
            .get(..prep.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prep))
        {
            if let Some(rest) = current.get(prep.len()..) {
                let trimmed = rest.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    current.to_string()
}

/// Une líneas de continuación de un mismo paso partido por saltos de línea OCR/PDF y divide pasos en línea.
fn merge_step_continuation_lines(raw_lines: &[String], pat: &CompiledPatterns) -> Vec<String> {
    if raw_lines.is_empty() {
        return Vec::new();
    }

    let has_numbered = raw_lines
        .iter()
        .any(|line| looks_like_numbered_step(strip_leading_bullet(line), pat));

    let mut merged: Vec<String> = Vec::with_capacity(raw_lines.len());
    for raw in raw_lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }

        if has_numbered {
            let stripped = strip_leading_bullet(trimmed);
            if looks_like_numbered_step(stripped, pat) || merged.is_empty() {
                merged.push(trimmed.to_string());
            } else if let Some(prev) = merged.last_mut() {
                prev.push(' ');
                prev.push_str(trimmed);
            }
        } else {
            let should_join = merged.last().is_some_and(|prev| {
                let prev_trimmed = prev.trim_end();
                let ends_sentence = prev_trimmed
                    .chars()
                    .last()
                    .is_some_and(|c| matches!(c, '.' | '!' | '?' | ':'));
                let has_bullet = strip_leading_bullet(trimmed).len() < trimmed.len();
                let starts_lower = trimmed.chars().next().is_some_and(char::is_lowercase);
                !ends_sentence && !has_bullet && starts_lower
            });
            if should_join {
                if let Some(prev) = merged.last_mut() {
                    prev.push(' ');
                    prev.push_str(trimmed);
                }
            } else {
                merged.push(trimmed.to_string());
            }
        }
    }

    let mut out = Vec::with_capacity(merged.len());
    for line in &merged {
        out.extend(split_step_chunks(line, pat));
    }
    out
}

/// Divide líneas de preparación que puedan contener pasos numerados en línea ("1. Pelar... 2. Hornear...").
fn split_step_chunks(line: &str, pat: &CompiledPatterns) -> Vec<String> {
    let stripped = strip_leading_bullet(line);
    if stripped.is_empty() {
        return Vec::new();
    }

    // Si hay múltiples marcadores "1. ... 2. ..." en el mismo párrafo
    let matches: Vec<_> = pat.inline_steps_split.find_iter(stripped).collect();
    if matches.len() >= 2 {
        let mut chunks = Vec::new();
        for (idx, m) in matches.iter().enumerate() {
            let start = m.end();
            let end = matches
                .get(idx + 1)
                .map_or(stripped.len(), |next_m| next_m.start());
            let piece = stripped[start..end].trim();
            if !piece.is_empty() {
                chunks.push(piece.to_string());
            }
        }
        if !chunks.is_empty() {
            return chunks;
        }
    }

    if let Some(cap) = pat.step_numbered.captures(stripped) {
        if let Some(body) = cap.get(2).or_else(|| cap.get(3)) {
            return vec![body.as_str().trim().to_string()];
        }
    }

    vec![stripped.to_string()]
}

fn build_steps(raw_step_lines: &[String], pat: &CompiledPatterns) -> Vec<StepItem> {
    let mut steps = Vec::with_capacity(raw_step_lines.len());
    for raw in raw_step_lines {
        let instruction = raw.trim();
        if instruction.is_empty() {
            continue;
        }
        let step_number = u16::try_from(steps.len() + 1).unwrap_or(u16::MAX);
        let timer_seconds = extract_timer_seconds(instruction, pat);
        let temperature_celsius = extract_temperature_celsius(instruction, pat);
        steps.push(StepItem {
            step_number,
            instruction: instruction.to_string(),
            timer_seconds,
            temperature_celsius,
        });
    }
    steps
}

/// Extrae el tiempo de cocción/reposo en segundos de una instrucción en español,
/// sumando todas las duraciones no solapadas encontradas en el paso (con aritmética saturada).
pub fn parse_timer_seconds(instruction: &str) -> Option<u32> {
    let pat = patterns().ok()?;
    extract_timer_seconds_inner(instruction, pat)
}

fn extract_timer_seconds(instruction: &str, pat: &CompiledPatterns) -> Option<u32> {
    extract_timer_seconds_inner(instruction, pat)
}

fn mask_spans_in_text(text: &mut String, spans: &[(usize, usize)]) {
    for &(start, end) in spans {
        if start <= end && text.is_char_boundary(start) && text.is_char_boundary(end) {
            let spaces = " ".repeat(end - start);
            text.replace_range(start..end, &spaces);
        }
    }
}

fn parse_hm_dot_notation(token: &str) -> Option<u32> {
    let (hh_str, mm_str) = token.split_once('.')?;
    if mm_str.len() != 2 || !mm_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hh = hh_str.parse::<u32>().ok()?;
    let mm = mm_str.parse::<u32>().ok()?;
    if mm >= 60 {
        return None;
    }
    Some(
        hh.saturating_mul(3600)
            .saturating_add(mm.saturating_mul(60)),
    )
}

fn extract_timer_seconds_inner(instruction: &str, pat: &CompiledPatterns) -> Option<u32> {
    let mut working = instruction.to_string();
    let mut total_seconds = 0_u32;

    // 1. "(N|una)? hora(s) y media | y cuarto | menos cuarto"
    let mut matched_spans = Vec::new();
    for cap in pat.time_hour_fraction.captures_iter(&working) {
        let Some(full) = cap.get(0) else {
            continue;
        };
        let h: u32 = match cap.get(1).map(|m| m.as_str()) {
            None => 1,
            Some(s) if s.eq_ignore_ascii_case("una") => 1,
            Some(s) => s.parse().unwrap_or(1),
        };
        let suffix = cap
            .get(2)
            .map(|m| m.as_str().to_lowercase())
            .unwrap_or_default();
        let base = h.saturating_mul(3600);
        let secs = if suffix.contains("media") {
            base.saturating_add(1800)
        } else if suffix.contains("menos") {
            base.saturating_sub(900)
        } else {
            base.saturating_add(900)
        };
        total_seconds = total_seconds.saturating_add(secs);
        matched_spans.push((full.start(), full.end()));
    }
    mask_spans_in_text(&mut working, &matched_spans);

    // 2. "(N|tres|un)? cuarto(s) de hora"
    matched_spans.clear();
    for cap in pat.time_quarter_hours.captures_iter(&working) {
        let Some(full) = cap.get(0) else {
            continue;
        };
        let count: u32 = match cap.get(1).map(|m| m.as_str().to_lowercase()).as_deref() {
            None | Some("un" | "uno" | "una") => 1,
            Some("dos") => 2,
            Some("tres") => 3,
            Some("cuatro") => 4,
            Some(num) => num.parse().unwrap_or(1),
        };
        total_seconds = total_seconds.saturating_add(count.saturating_mul(900));
        matched_spans.push((full.start(), full.end()));
    }
    mask_spans_in_text(&mut working, &matched_spans);

    // 3. "media hora" y "una hora"
    matched_spans.clear();
    for m in pat.time_media_hora.find_iter(&working) {
        total_seconds = total_seconds.saturating_add(1800);
        matched_spans.push((m.start(), m.end()));
    }
    mask_spans_in_text(&mut working, &matched_spans);

    matched_spans.clear();
    for m in pat.time_una_hora.find_iter(&working) {
        total_seconds = total_seconds.saturating_add(3600);
        matched_spans.push((m.start(), m.end()));
    }
    mask_spans_in_text(&mut working, &matched_spans);

    // 4. Horas numéricas ("2 horas", "1,5 h", "1.30 h")
    matched_spans.clear();
    for cap in pat.time_hours.captures_iter(&working) {
        let Some(full) = cap.get(0) else {
            continue;
        };
        if let Some(m) = cap.get(1) {
            if let Some(secs) = parse_hm_dot_notation(m.as_str()) {
                total_seconds = total_seconds.saturating_add(secs);
                matched_spans.push((full.start(), full.end()));
            } else if let Some(hours) = parse_spanish_number_token(m.as_str()) {
                let secs = (hours * 3600.0).round() as u32;
                total_seconds = total_seconds.saturating_add(secs);
                matched_spans.push((full.start(), full.end()));
            }
        }
    }
    mask_spans_in_text(&mut working, &matched_spans);

    // 5. Rangos de minutos ("20-25 min", "25 a 30 minutos") -> límite superior
    matched_spans.clear();
    for cap in pat.time_range_min.captures_iter(&working) {
        let Some(full) = cap.get(0) else {
            continue;
        };
        let upper = cap
            .get(2)
            .and_then(|m| m.as_str().parse::<u32>().ok())
            .unwrap_or(0);
        if upper > 0 {
            total_seconds = total_seconds.saturating_add(upper.saturating_mul(60));
            matched_spans.push((full.start(), full.end()));
        }
    }
    mask_spans_in_text(&mut working, &matched_spans);

    // 6. Minutos individuales ("10 minutos", "30min")
    matched_spans.clear();
    for cap in pat.time_minutes.captures_iter(&working) {
        let Some(full) = cap.get(0) else {
            continue;
        };
        if let Some(m) = cap.get(1) {
            if let Ok(mins) = m.as_str().parse::<u32>() {
                total_seconds = total_seconds.saturating_add(mins.saturating_mul(60));
                matched_spans.push((full.start(), full.end()));
            }
        }
    }
    mask_spans_in_text(&mut working, &matched_spans);

    // 7. Segundos explícitos ("30 segundos", "45 seg")
    for cap in pat.time_seconds.captures_iter(&working) {
        if let Some(m) = cap.get(1) {
            if let Ok(secs) = m.as_str().parse::<u32>() {
                total_seconds = total_seconds.saturating_add(secs);
            }
        }
    }

    if total_seconds > 0 {
        Some(total_seconds)
    } else {
        None
    }
}

fn extract_temperature_celsius(instruction: &str, pat: &CompiledPatterns) -> Option<u16> {
    for cap in pat.temp_degrees.captures_iter(instruction) {
        if let Some(m) = cap.get(1) {
            if let Ok(raw_temp) = m.as_str().parse::<f64>() {
                let unit = cap
                    .get(2)
                    .map(|u| u.as_str().trim().to_lowercase())
                    .unwrap_or_default();
                let is_fahrenheit = unit.contains("fahrenheit") || unit.ends_with('f');
                let celsius = if is_fahrenheit {
                    (raw_temp - 32.0) * 5.0 / 9.0
                } else {
                    raw_temp
                };
                if celsius.is_finite() {
                    let rounded = celsius.round();
                    if (30.0..=350.0).contains(&rounded) {
                        return Some(rounded as u16);
                    }
                }
            }
        }
    }

    // Expresiones cualitativas tradicionales españolas (`SPEC.md` §6.1)
    let norm = normalize_search_text(instruction);
    if norm.contains("horno fuerte")
        || norm.contains("horno muy caliente")
        || norm.contains("horno alto")
    {
        return Some(220);
    }
    if norm.contains("horno medio") || norm.contains("horno moderado") {
        return Some(180);
    }
    if norm.contains("horno suave") || norm.contains("horno bajo") || norm.contains("horno lento") {
        return Some(150);
    }

    None
}

/// Infiere determinísticamente el `FlavorProfile` (`0..=5`) ponderando `flavor_contribution` de `food_catalog`.
fn infer_flavor_profile(
    ingredients: &[IngredientItem],
    catalog: &FoodCatalogIndex,
) -> FlavorProfile {
    let mut acc = [0.0_f64; 6]; // sweet, salty, sour, bitter, umami, spicy
    let mut total_weight = 0.0_f64;
    let mut has_hot_chili = false;
    let mut has_strong_sweetener = false;

    for ing in ingredients {
        let Some(food) = ing
            .canonical_food_id
            .as_deref()
            .and_then(|id| catalog.get_by_id(id))
        else {
            continue;
        };

        if matches!(food.food_id.as_str(), "guindilla" | "pimenton_picante") {
            has_hot_chili = true;
        }
        if food.culinary_role == CulinaryRole::Sweetener
            && ing.normalized_grams.unwrap_or(0.0) >= 25.0
        {
            has_strong_sweetener = true;
        }

        let grams = ing.normalized_grams.unwrap_or(15.0).max(0.2);
        let role_boost = match food.culinary_role {
            CulinaryRole::Spice => 2.4,
            CulinaryRole::Sweetener => 1.5,
            CulinaryRole::Liquid if food.food_id == "agua" => 0.1,
            _ => 1.0,
        };
        let w = (1.0 + grams).ln() * role_boost;
        total_weight += w;

        let fc = food.flavor_contribution;
        acc[0] += fc.sweet * w;
        acc[1] += fc.salty * w;
        acc[2] += fc.sour * w;
        acc[3] += fc.bitter * w;
        acc[4] += fc.umami * w;
        acc[5] += fc.spicy * w;
    }

    if total_weight <= 0.0 {
        return FlavorProfile {
            sweet: 1,
            salty: 2,
            sour: 0,
            bitter: 0,
            umami: 2,
            spicy: 0,
        };
    }

    let quantize = |sum: f64| -> u8 {
        let avg = sum / total_weight;
        let scaled = (avg * 1.65).round();
        if scaled <= 0.0 {
            0
        } else if scaled >= 5.0 {
            5
        } else {
            scaled as u8
        }
    };

    let mut profile = FlavorProfile {
        sweet: quantize(acc[0]),
        salty: quantize(acc[1]),
        sour: quantize(acc[2]),
        bitter: quantize(acc[3]),
        umami: quantize(acc[4]),
        spicy: quantize(acc[5]),
    };

    if has_hot_chili && profile.spicy < 3 {
        profile.spicy = 3;
    }
    if has_strong_sweetener && profile.sweet < 4 {
        profile.sweet = 4;
    }

    profile
}

fn words_contain_phrase(words: &[&str], phrase: &str) -> bool {
    let target: Vec<&str> = phrase.split_whitespace().collect();
    if target.is_empty() || words.len() < target.len() {
        return false;
    }
    words.windows(target.len()).any(|w| w == target.as_slice())
}

fn infer_dish_category(
    title: &str,
    ingredients: &[IngredientItem],
    steps: &[StepItem],
    catalog: &FoodCatalogIndex,
) -> DishCategory {
    let norm_title = normalize_search_text(title);
    let title_words: Vec<&str> = norm_title.split_whitespace().collect();

    // 0. Reglas específicas de dos o más palabras para desambiguar cabeceras polisémicas
    // ("cóctel de" + marisco, "crema pastelera", "crema de" + licor, "flan de" + verdura,
    // "tostadas francesas", "huevos batidos", "arroz caldoso").
    for savory_cocktail in [
        "coctel de gambas",
        "coctel de gamba",
        "coctel de langostinos",
        "coctel de langostino",
        "coctel de marisco",
        "coctel de mariscos",
        "coctel de cangrejo",
        "coctel de aguacate",
        "coctel de salmon",
        "coctel de pulpo",
    ] {
        if words_contain_phrase(&title_words, savory_cocktail) {
            return DishCategory::Starter;
        }
    }

    for savory_flan in [
        "flan de verdura",
        "flan de verduras",
        "flan de calabacin",
        "flan de espinacas",
        "flan de esparragos",
        "flan de puerros",
        "flan de setas",
        "flan de coliflor",
        "flan de zanahoria",
        "flan de berenjena",
        "flan de pescado",
    ] {
        if words_contain_phrase(&title_words, savory_flan) {
            return DishCategory::Starter;
        }
    }

    for cream_liquor in [
        "crema de orujo",
        "crema de whisky",
        "crema de aguardiente",
        "crema de licor",
        "crema de ron",
        "crema de anis",
    ] {
        if words_contain_phrase(&title_words, cream_liquor) {
            return DishCategory::Drink;
        }
    }

    for dessert_phrase in [
        "crema pastelera",
        "crema catalana",
        "tostada francesa",
        "tostadas francesas",
    ] {
        if words_contain_phrase(&title_words, dessert_phrase) {
            return DishCategory::Dessert;
        }
    }

    for main_phrase in [
        "arroz caldoso",
        "arroces caldosos",
        "huevo batido",
        "huevos batidos",
    ] {
        if words_contain_phrase(&title_words, main_phrase) {
            return DishCategory::Main;
        }
    }

    // 1. Bebidas (comparación por palabra/frase completa sobre el título)
    for kw in [
        "sangria",
        "sangrias",
        "batido",
        "batidos",
        "limonada",
        "limonadas",
        "horchata",
        "horchatas",
        "granizado",
        "granizados",
        "zumo",
        "zumos",
        "chocolate a la taza",
        "coctel",
        "cocteles",
        "agua de valencia",
    ] {
        if words_contain_phrase(&title_words, kw) {
            return DishCategory::Drink;
        }
    }

    // 2. Salsas
    for kw in [
        "salsa",
        "salsas",
        "alioli",
        "mayonesa",
        "mahonesa",
        "vinagreta",
        "mojo",
        "bechamel",
        "romesco",
        "pesto",
    ] {
        if words_contain_phrase(&title_words, kw)
            && !words_contain_phrase(&title_words, "en salsa")
            && !words_contain_phrase(&title_words, "con salsa")
        {
            return DishCategory::Sauce;
        }
    }

    // 3. Postres y dulces tradicionales
    for kw in [
        "bizcocho",
        "bizcochos",
        "tarta",
        "tartas",
        "tartaleta",
        "tartaletas",
        "flan",
        "flanes",
        "natillas",
        "arroz con leche",
        "torrija",
        "torrijas",
        "magdalena",
        "magdalenas",
        "galleta",
        "galletas",
        "churro",
        "churros",
        "bunuelo",
        "bunuelos",
        "sopaipilla",
        "sopaipillas",
        "leche frita",
        "brownie",
        "brownies",
        "mousse",
        "roscon",
        "roscones",
        "polvoron",
        "polvorones",
        "mantecado",
        "mantecados",
        "postre",
        "postres",
        "peras al vino",
        "manzanas asadas",
        "quesada",
    ] {
        if words_contain_phrase(&title_words, kw) {
            return DishCategory::Dessert;
        }
    }

    // 4. Sopas, cremas y cuchara fría/caliente líquida
    if title_words.first() == Some(&"crema") {
        return DishCategory::Soup;
    }
    for kw in [
        "sopa",
        "sopas",
        "crema de",
        "cremas de",
        "gazpacho",
        "salmorejo",
        "ajoblanco",
        "ajo blanco",
        "caldo",
        "caldos",
        "consome",
        "pure de",
    ] {
        if words_contain_phrase(&title_words, kw) {
            return DishCategory::Soup;
        }
    }

    // 5. Entrantes, ensaladas y tapas
    for kw in [
        "tartar",
        "tartares",
        "ensalada",
        "ensaladas",
        "ensaladilla",
        "croqueta",
        "croquetas",
        "gambas al ajillo",
        "patatas bravas",
        "huevos rellenos",
        "boquerones en vinagre",
        "tosta",
        "tostas",
        "tostada",
        "tostadas",
        "aperitivo",
        "aperitivos",
        "entrante",
        "entrantes",
        "escalivada",
        "pulpo a la gallega",
        "pimientos del piquillo rellenos",
    ] {
        if words_contain_phrase(&title_words, kw) {
            return DishCategory::Starter;
        }
    }

    // 6. Heurística por composición de ingredientes cuando el título es ambiguo ("Receta de la abuela")
    let mut sweetener_grams = 0.0;
    let mut savory_protein_grams = 0.0;
    for ing in ingredients {
        if let Some(food) = ing
            .canonical_food_id
            .as_deref()
            .and_then(|id| catalog.get_by_id(id))
        {
            let g = ing.normalized_grams.unwrap_or(0.0);
            if food.culinary_role == CulinaryRole::Sweetener {
                sweetener_grams += g;
            } else if food.culinary_role == CulinaryRole::Protein && food.food_id != "huevo" {
                savory_protein_grams += g;
            }
        }
    }

    if sweetener_grams >= 50.0 && savory_protein_grams == 0.0 {
        return DishCategory::Dessert;
    }

    let steps_text = steps
        .iter()
        .map(|s| normalize_search_text(&s.instruction))
        .collect::<Vec<_>>()
        .join(" ");
    if steps_text.contains("triturar hasta obtener una crema fina") && savory_protein_grams == 0.0 {
        return DishCategory::Soup;
    }

    DishCategory::Main
}

fn estimate_prep_and_cook_minutes(
    ingredients: &[IngredientItem],
    steps: &[StepItem],
) -> (u16, u16) {
    let total_timer_secs: u32 = steps
        .iter()
        .filter_map(|s| s.timer_seconds)
        .fold(0_u32, u32::saturating_add);
    // Sin ningún tiempo en los pasos no se sabe cuánto se tarda: mejor no decir nada.
    if total_timer_secs == 0 {
        return (0, 0);
    }
    let cook_minutes = u16::try_from(total_timer_secs.div_ceil(60)).unwrap_or(60);

    let base_prep = ingredients.len().saturating_add(steps.len()).clamp(5, 35);
    let prep_minutes = u16::try_from(base_prep).unwrap_or(10);
    // La suma debe caber en el total que admite `RecipeDocV1::validate`.
    fit_phase_minutes_to_total(prep_minutes, cook_minutes)
}

fn infer_difficulty(
    ingredients: &[IngredientItem],
    steps: &[StepItem],
    total_minutes: u16,
) -> Difficulty {
    if ingredients.len() >= 12 || steps.len() >= 8 || total_minutes >= 120 {
        Difficulty::Hard
    } else if ingredients.len() >= 7 || steps.len() >= 4 || total_minutes >= 45 {
        Difficulty::Medium
    } else {
        Difficulty::Easy
    }
}

fn rescue_ingredients_from_prose(text: &str, catalog: &FoodCatalogIndex) -> Vec<IngredientItem> {
    let norm = normalize_search_text(text);
    let mut found = Vec::new();
    for entry in catalog.entries() {
        let entry_norm = normalize_search_text(&entry.name_es);
        let words: Vec<&str> = entry_norm.split_whitespace().collect();
        if !words.is_empty()
            && norm
                .split_whitespace()
                .any(|w| w == words[0] && w.len() >= 4)
        {
            let default_grams = entry.avg_unit_weight_g.or(Some(50.0));
            found.push(IngredientItem {
                id: new_uuid_v7(),
                display_text: entry.name_es.clone(),
                canonical_food_id: Some(entry.food_id.clone()),
                quantity_value: Some(1.0),
                quantity_unit: Some("unidad".to_string()),
                normalized_grams: default_grams,
                scaling_mode: if entry.culinary_role == CulinaryRole::Spice {
                    ScalingMode::SublinearSpice
                } else {
                    ScalingMode::Linear
                },
                optional: false,
            });
            if found.len() >= 5 {
                break;
            }
        }
    }
    found
}

fn synthesize_fallback_title(ingredients: &[IngredientItem], catalog: &FoodCatalogIndex) -> String {
    for ing in ingredients {
        if let Some(food) = ing
            .canonical_food_id
            .as_deref()
            .and_then(|id| catalog.get_by_id(id))
        {
            if !matches!(food.culinary_role, CulinaryRole::Spice | CulinaryRole::Fat) {
                return format!("Receta casera de {}", food.name_es.to_lowercase());
            }
        }
    }
    "Receta familiar".to_string()
}

/// Parsea determinísticamente una línea individual de ingrediente en español (reutilizable por `crates/importer`).
pub fn parse_ingredient_line(
    raw_line: &str,
    catalog: &FoodCatalogIndex,
) -> Result<Vec<IngredientItem>, HeuristicNlpError> {
    let pat = patterns()?;
    Ok(parse_ingredient_entry(raw_line, catalog, pat))
}

/// Construye un `StepItem` extrayendo `timer_seconds` y `temperature_celsius` de una instrucción en español.
pub fn parse_step_instruction(
    step_number: u16,
    instruction: &str,
) -> Result<StepItem, HeuristicNlpError> {
    let pat = patterns()?;
    let trimmed = instruction.trim();
    Ok(StepItem {
        step_number,
        instruction: trimmed.to_string(),
        timer_seconds: extract_timer_seconds(trimmed, pat),
        temperature_celsius: extract_temperature_celsius(trimmed, pat),
    })
}

/// Infiere determinísticamente el `FlavorProfile` a partir de la lista de ingredientes resueltos.
pub fn infer_flavors_from_ingredients(
    ingredients: &[IngredientItem],
    catalog: &FoodCatalogIndex,
) -> FlavorProfile {
    infer_flavor_profile(ingredients, catalog)
}

/// Infiere determinísticamente la categoría gastronómica del plato a partir del título, ingredientes y pasos.
pub fn infer_category_from_recipe(
    title: &str,
    ingredients: &[IngredientItem],
    steps: &[StepItem],
    catalog: &FoodCatalogIndex,
) -> DishCategory {
    infer_dish_category(title, ingredients, steps, catalog)
}

/// Infiere determinísticamente la dificultad a partir de la cantidad de ingredientes, pasos y minutos totales.
pub fn infer_difficulty_from_recipe(
    ingredients: &[IngredientItem],
    steps: &[StepItem],
    total_minutes: u16,
) -> Difficulty {
    infer_difficulty(ingredients, steps, total_minutes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seed_builder::default_food_catalog;

    #[test]
    fn short_titles_with_servings_are_not_lost() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        for (first_line, title) in [
            (
                "Lentejas Estofadas Caseras (4 personas)",
                "Lentejas Estofadas Caseras",
            ),
            ("Natillas (6 personas)", "Natillas"),
            ("Natillas\nPara 6 personas", "Natillas"),
        ] {
            let text = format!(
                "{first_line}\nIngredientes:\n- 500 ml de leche\nPreparación:\n1. Calentar 5 minutos."
            );
            let doc = parse_ocr_recipe(&text, &catalog).expect("parse");
            assert_eq!(doc.title, title);
        }
    }

    #[test]
    fn parses_dirty_handwritten_spanish_ocr_recipe() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let ocr = "
        === BIZCOCHO DE YOGUR Y LIMÓN (6 personas) ===
        El toque de la abuela: No abrir el horno antes de tiempo.

        Ingredientes:
        - 3 huevos M
        - 1 yogur natural
        - l/2 vaso de leche
        - 2 cdas de AOVE
        - 250g harina de trigo
        - 150 g de azúcar
        - 1 sobre de levadura química
        - Ralladura de 1 limón
        - 1 pizca de sal

        Preparación:
        1. Precalentar a horno medio y batir los huevos con el azúcar.
        2. Añadir el yogur, la leche, el AOVE y el limón. Incorporar harina y levadura tamizadas.
        3. Hornear 25 min a 180ºC hasta que al pinchar salga limpio.
        ";

        let doc = parse_ocr_recipe(ocr, &catalog).expect("parsed recipe");
        assert_eq!(doc.title, "BIZCOCHO DE YOGUR Y LIMÓN");
        assert_eq!(doc.servings_base, 6);
        assert_eq!(doc.category, DishCategory::Dessert);
        assert!(doc
            .author_note
            .as_deref()
            .unwrap_or("")
            .contains("No abrir el horno"));
        assert_eq!(doc.ingredients.len(), 9);
        assert_eq!(doc.steps.len(), 3);
        assert_eq!(doc.steps[0].temperature_celsius, Some(180));
        assert_eq!(doc.steps[2].timer_seconds, Some(1500));
        assert_eq!(doc.steps[2].temperature_celsius, Some(180));
        assert!(doc.flavors.sweet >= 3);

        // Verificar modos de escalado automáticos
        let levadura = doc
            .ingredients
            .iter()
            .find(|i| i.canonical_food_id.as_deref() == Some("levadura_quimica"))
            .expect("levadura");
        assert_eq!(levadura.scaling_mode, ScalingMode::Leavening);

        let sal = doc
            .ingredients
            .iter()
            .find(|i| i.canonical_food_id.as_deref() == Some("sal"))
            .expect("sal");
        assert_eq!(sal.scaling_mode, ScalingMode::SublinearSpice);
    }

    #[test]
    fn ingredient_line_ignores_non_finite_quantities() {
        let catalog = FoodCatalogIndex::new(vec![]);
        for line in [
            "2-inf g de harina",
            "1-infinity cucharadas de sal",
            "1e308/0.001 g de sal",
        ] {
            let items = parse_ingredient_line(line, &catalog).expect("parse ingredient");
            assert!(!items.is_empty(), "expected at least one item for {line:?}");
            for item in &items {
                assert_eq!(
                    item.quantity_value, None,
                    "expected quantity_value=None for {line:?}, got {:?}",
                    item.quantity_value
                );
            }
        }
    }

    #[test]
    fn recipe_with_non_finite_quantity_text_validates() {
        let catalog = FoodCatalogIndex::new(vec![]);
        let mut ingredients = Vec::new();
        for line in [
            "2-inf g de harina",
            "1-infinity cucharadas de sal",
            "1e308/0.001 g de sal",
        ] {
            ingredients.extend(parse_ingredient_line(line, &catalog).expect("parse ingredient"));
        }
        let doc = RecipeDocV1 {
            schema_version: RECIPE_SCHEMA_VERSION_V1,
            id: "r-non-finite".to_string(),
            title: "Caldo".to_string(),
            author_note: None,
            servings_base: 4,
            prep_minutes: 15,
            cook_minutes: 30,
            difficulty: Difficulty::Medium,
            category: DishCategory::Main,
            flavors: FlavorProfile {
                sweet: 1,
                salty: 3,
                sour: 1,
                bitter: 0,
                umami: 4,
                spicy: 1,
            },
            ingredients,
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Hervir.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        };
        assert!(
            doc.validate().is_ok(),
            "validate failed: {:?}",
            doc.validate()
        );
    }

    #[test]
    fn ranges_and_fractions_keep_their_values() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let ajo = parse_ingredient_line("2-3 dientes de ajo", &catalog).expect("parse ajo");
        assert_eq!(ajo.len(), 1);
        assert_eq!(ajo[0].quantity_value, Some(3.0));

        let cebolla = parse_ingredient_line("1/2 cebolla", &catalog).expect("parse cebolla");
        assert_eq!(cebolla.len(), 1);
        assert_eq!(cebolla[0].quantity_value, Some(0.5));
    }

    #[test]
    fn dot_is_thousands_separator() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let qty = |linea: &str| -> Option<f64> {
            parse_ingredient_line(linea, &catalog)
                .expect("ingrediente")
                .remove(0)
                .quantity_value
        };

        assert_eq!(qty("1.500 g de patatas"), Some(1500.0));
        assert_eq!(qty("1.000 g de harina"), Some(1000.0));
        assert_eq!(qty("2.500 ml de caldo"), Some(2500.0));
        assert_eq!(qty("1.250,5 g de harina"), Some(1250.5));
        assert_eq!(qty("1.5 kg de patatas"), Some(1.5));
        assert_eq!(qty("1,5 kg de patatas"), Some(1.5));
        assert_eq!(qty("1'5 kg de patatas"), Some(1.5));
    }

    #[test]
    fn unit_followed_by_y_medio() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let ingrediente = |linea: &str| -> (Option<f64>, Option<String>, Option<f64>) {
            let item = parse_ingredient_line(linea, &catalog)
                .expect("ingrediente")
                .remove(0);
            (
                item.quantity_value,
                item.quantity_unit,
                item.normalized_grams,
            )
        };

        assert_eq!(
            ingrediente("1 kg y medio de patatas"),
            (Some(1.5), Some("kg".to_string()), Some(1500.0))
        );
        let (qty_leche, unit_leche, grams_leche) = ingrediente("1 litro y medio de leche");
        assert_eq!(qty_leche, Some(1.5));
        assert_eq!(unit_leche.as_deref(), Some("l"));
        assert!(grams_leche.is_some());

        assert_eq!(
            ingrediente("kilo y medio de mejillones"),
            (Some(1.5), Some("kg".to_string()), Some(1500.0))
        );
        assert_eq!(
            ingrediente("1 kg y cuarto de harina"),
            (Some(1.25), Some("kg".to_string()), Some(1250.0))
        );

        let sal_pimienta =
            parse_ingredient_line("Sal y pimienta", &catalog).expect("sal y pimienta");
        assert_eq!(sal_pimienta.len(), 2);
    }

    #[test]
    fn fraction_de_unit_keeps_unit() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let ingrediente = |linea: &str| -> (Option<f64>, Option<String>, Option<f64>) {
            let item = parse_ingredient_line(linea, &catalog)
                .expect("ingrediente")
                .remove(0);
            (
                item.quantity_value,
                item.quantity_unit,
                item.normalized_grams,
            )
        };

        let (cantidad, unidad, gramos) = ingrediente("3/4 de taza de azúcar");
        assert_eq!(cantidad, Some(0.75));
        assert_eq!(unidad.as_deref(), Some("taza"));
        assert!(gramos.is_some(), "unidad {unidad:?}, gramos {gramos:?}");

        let (cantidad, unidad, _) = ingrediente("1/4 de litro de leche");
        assert_eq!(cantidad, Some(0.25));
        assert_eq!(unidad.as_deref(), Some("l"));

        assert_eq!(
            ingrediente("un cuarto de kilo de harina"),
            (Some(0.25), Some("kg".to_string()), Some(250.0))
        );

        let (cantidad, unidad, gramos) = ingrediente("tres cuartos de taza de azúcar");
        assert_eq!(cantidad, Some(0.75));
        assert_eq!(unidad.as_deref(), Some("taza"));
        assert!(gramos.is_some());

        let (cantidad, unidad, _) = ingrediente("un tercio de taza de azúcar");
        assert!(
            cantidad.is_some_and(|v| (v - (1.0 / 3.0)).abs() < 1e-6),
            "cantidad={cantidad:?}"
        );
        assert_eq!(unidad.as_deref(), Some("taza"));

        // Regresiones preservadas
        let (cantidad, unidad, gramos) = ingrediente("1/2 l de leche");
        assert_eq!(cantidad, Some(0.5));
        assert_eq!(unidad.as_deref(), Some("l"));
        assert!(gramos.is_some());

        assert_eq!(
            ingrediente("medio kilo de harina"),
            (Some(0.5), Some("kg".to_string()), Some(500.0))
        );
    }

    #[test]
    fn photo_text_with_misread_header_and_glued_numbers_keeps_ingredients_and_steps_apart() {
        let text =
            "Arroz con leche\nPara 6 personas\nIngredientes:\n( litro de leche\n150 g de arroz\nIrama de canela\n\
                    Preparació:\n1. Hervir la leche.\n2. Añadir el arroz y cocer 40 minutos.\n\
                    3.Echar el azúcar y remover 5 minutos.";
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let parsed = parse_ocr_recipe(text, &catalog);
        let Ok(parsed) = parsed else {
            panic!("la receta debería leerse");
        };
        let amounts: Vec<Option<f64>> = parsed
            .ingredients
            .iter()
            .map(|i| i.quantity_value)
            .collect();
        assert_eq!(amounts, vec![Some(1.0), Some(150.0), Some(1.0)]);
        assert_eq!(parsed.ingredients[0].display_text, "1 litro de leche");
        assert_eq!(parsed.steps.len(), 3);
        assert_eq!(
            parsed.steps[2].instruction,
            "Echar el azúcar y remover 5 minutos."
        );
    }
}
