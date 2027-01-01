#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::sync::OnceLock;

use recetario_domain::{
    fit_phase_minutes_to_total, new_uuid_v7, normalize_search_text, DishCategory, DomainError,
    IngredientItem, RecipeDocV1, StepItem, RECIPE_SCHEMA_VERSION_V1,
};
use recetario_heuristic_nlp::{
    infer_category_from_recipe, infer_difficulty_from_recipe, infer_flavors_from_ingredients,
    parse_ingredient_line, parse_step_instruction, HeuristicNlpError,
};
use recetario_nutrition::FoodCatalogIndex;
use regex::Regex;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Errores tipados y serializables del importador Web `schema.org/Recipe` y limpiador OCR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ImporterError {
    #[error("el documento HTML está vacío")]
    EmptyHtml,

    #[error("no se encontró ningún bloque schema.org/Recipe en el HTML")]
    RecipeSchemaNotFound,

    #[error("el bloque schema.org/Recipe carece de título válido")]
    MissingTitle,

    #[error("el bloque schema.org/Recipe carece de ingredientes válidos")]
    MissingIngredients,

    #[error("el bloque schema.org/Recipe carece de pasos de preparación válidos")]
    MissingInstructions,

    #[error("error del parser heurístico culinario: {0}")]
    Heuristic(#[from] HeuristicNlpError),

    #[error("error de validación del documento RecipeDocV1: {0}")]
    Domain(#[from] DomainError),

    #[error("error interno inicializando selector o expresión regular: {0}")]
    InternalInit(String),
}

/// Bloque espacial de texto devuelto por motores OCR nativos (`VisionKit` / `ML Kit Text Recognition`, `SPEC.md` §6.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrTextBlock {
    pub text: String,
    /// Coordenada horizontal normalizada o en píxeles (borde izquierdo).
    pub x: f32,
    /// Coordenada vertical normalizada o en píxeles (borde superior).
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

struct ImporterRegexes {
    iso_duration: Regex,
    first_integer: Regex,
    ocr_temp_zero_fix: Regex,
    ocr_gram_zero_fix: Regex,
}

fn importer_regexes() -> Result<&'static ImporterRegexes, ImporterError> {
    static CACHE: OnceLock<Result<ImporterRegexes, String>> = OnceLock::new();
    let res = CACHE.get_or_init(|| {
        let build = || -> Result<ImporterRegexes, regex::Error> {
            Ok(ImporterRegexes {
                iso_duration: Regex::new(
                    r"(?i)^P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?)?$",
                )?,
                first_integer: Regex::new(r"\b(\d{1,3})\b")?,
                ocr_temp_zero_fix: Regex::new(r"(?i)\b([12]\d)[oO]\s*(º\s*c|°\s*c|º|°)")?,
                ocr_gram_zero_fix: Regex::new(r"(?i)\b(\d{1,2})[oO]\s*(g|gr|ml)\b")?,
            })
        };
        build().map_err(|e| e.to_string())
    });

    match res {
        Ok(r) => Ok(r),
        Err(msg) => Err(ImporterError::InternalInit(msg.clone())),
    }
}

/// Extrae una receta estructurada `RecipeDocV1` desde HTML crudo leyendo bloques `application/ld+json`
/// (`schema.org/Recipe`, incluyendo `@graph`, arrays anidados y `mainEntity`) sin usar ningún LLM (`SPEC.md` §6.1).
pub fn import_recipe_from_html(
    raw_html: &str,
    catalog: &FoodCatalogIndex,
) -> Result<RecipeDocV1, ImporterError> {
    if raw_html.trim().is_empty() {
        return Err(ImporterError::EmptyHtml);
    }

    let rx = importer_regexes()?;
    let document = Html::parse_document(raw_html);
    let ld_selector = Selector::parse(
        r#"script[type="application/ld+json"], script[type='application/ld+json']"#,
    )
    .map_err(|e| ImporterError::InternalInit(format!("{e:?}")))?;

    let mut recipe_node: Option<Value> = None;
    for script_el in document.select(&ld_selector) {
        let raw_script = script_el.text().collect::<Vec<_>>().join("");
        let sanitized = sanitize_json_ld_payload(&raw_script);
        if sanitized.is_empty() {
            continue;
        }
        if let Ok(json_val) = serde_json::from_str::<Value>(&sanitized) {
            if let Some(found) = find_recipe_json_node(&json_val) {
                recipe_node = Some(found.clone());
                break;
            }
        }
    }

    let Some(node) = recipe_node else {
        return Err(ImporterError::RecipeSchemaNotFound);
    };

    convert_schema_org_recipe(&node, catalog, rx)
}

fn sanitize_json_ld_payload(raw: &str) -> String {
    let mut trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix("<!--") {
        trimmed = inner.trim_end_matches("-->").trim();
    }
    if let Some(inner) = trimmed.strip_prefix("<![CDATA[") {
        trimmed = inner.trim_end_matches("]]>").trim();
    }
    // Escapar saltos de línea literales no válidos dentro de cadenas JSON-LD mal generadas por blogs
    escape_raw_control_chars_in_json_strings(trimmed)
}

fn escape_raw_control_chars_in_json_strings(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;

    for ch in input.chars() {
        if in_string {
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                out.push(ch);
                escaped = true;
            } else if ch == '"' {
                out.push(ch);
                in_string = false;
            } else if ch == '\n' {
                out.push_str("\\n");
            } else if ch == '\r' {
                // omitir CR crudo dentro de literal JSON
            } else if ch == '\t' {
                out.push_str("\\t");
            } else {
                out.push(ch);
            }
        } else {
            if ch == '"' {
                in_string = true;
            }
            out.push(ch);
        }
    }
    out
}

/// Busca recursivamente un objeto cuyo `@type` sea `Recipe` (`"Recipe"`, `"https://schema.org/Recipe"`,
/// `["Recipe", ...]`) dentro de objetos raíz, arrays, `@graph` o `mainEntity`.
fn find_recipe_json_node(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(map) => {
            if let Some(type_val) = map.get("@type").or_else(|| map.get("type")) {
                if is_recipe_schema_type(type_val) {
                    return Some(value);
                }
            }
            for container_key in ["@graph", "mainEntity", "hasPart", "itemListElement"] {
                if let Some(nested) = map.get(container_key) {
                    if let Some(found) = find_recipe_json_node(nested) {
                        return Some(found);
                    }
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(found) = find_recipe_json_node(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn is_recipe_schema_type(type_val: &Value) -> bool {
    let matches_str = |s: &str| -> bool {
        let t = s.trim();
        t.eq_ignore_ascii_case("Recipe") || t.ends_with("/Recipe") || t.ends_with(":Recipe")
    };

    match type_val {
        Value::String(s) => matches_str(s),
        Value::Array(arr) => arr.iter().filter_map(Value::as_str).any(matches_str),
        _ => false,
    }
}

fn convert_schema_org_recipe(
    node: &Value,
    catalog: &FoodCatalogIndex,
    rx: &ImporterRegexes,
) -> Result<RecipeDocV1, ImporterError> {
    let title = node
        .get("name")
        .or_else(|| node.get("headline"))
        .and_then(value_to_clean_string)
        .filter(|s| !s.is_empty())
        .ok_or(ImporterError::MissingTitle)?;

    let author_note = node
        .get("description")
        .and_then(value_to_clean_string)
        .filter(|s| !s.is_empty())
        .map(|desc| truncate_chars(&desc, 280));

    let servings_base = node
        .get("recipeYield")
        .or_else(|| node.get("yield"))
        .and_then(|v| parse_recipe_yield(v, rx))
        .unwrap_or(4);

    let prep_opt = node
        .get("prepTime")
        .and_then(Value::as_str)
        .and_then(|s| parse_iso8601_duration_minutes(s, rx));
    let cook_opt = node
        .get("cookTime")
        .and_then(Value::as_str)
        .and_then(|s| parse_iso8601_duration_minutes(s, rx));
    let total_opt = node
        .get("totalTime")
        .and_then(Value::as_str)
        .and_then(|s| parse_iso8601_duration_minutes(s, rx));

    // Si hay `totalTime` y falta alguno de los otros tiempos, deducirlo con resta saturada;
    // si solo hay `totalTime`, asignarlo a cocción dejando preparación en 0 para no superar el total.
    let (mut prep_minutes, mut cook_minutes) = match (prep_opt, cook_opt, total_opt) {
        (Some(p), Some(c), _) => (p, c),
        (Some(p), None, Some(total)) => (p, total.saturating_sub(p)),
        (None, Some(c), Some(total)) => (total.saturating_sub(c), c),
        (None, None, Some(total)) => (0, total),
        (p_opt, c_opt, None) => (p_opt.unwrap_or(0), c_opt.unwrap_or(0)),
    };

    let raw_ingredients = extract_schema_ingredients(node);
    let mut ingredients: Vec<IngredientItem> = Vec::new();
    for raw_ing in raw_ingredients {
        let parsed = parse_ingredient_line(&raw_ing, catalog)?;
        ingredients.extend(parsed);
    }
    if ingredients.is_empty() {
        return Err(ImporterError::MissingIngredients);
    }

    let raw_instructions = extract_schema_instructions(node);
    let mut steps: Vec<StepItem> = Vec::new();
    for raw_step in raw_instructions {
        let cleaned = clean_html_fragment(&raw_step);
        if cleaned.is_empty() {
            continue;
        }
        let step_num = u16::try_from(steps.len() + 1).unwrap_or(u16::MAX);
        steps.push(parse_step_instruction(step_num, &cleaned)?);
    }
    if steps.is_empty() {
        return Err(ImporterError::MissingInstructions);
    }

    // Solo estimar tiempos cuando no hay `totalTime`, para respetar el total declarado por la receta
    if total_opt.is_none() {
        if cook_minutes == 0 {
            let step_secs: u32 = steps
                .iter()
                .filter_map(|s| s.timer_seconds)
                .fold(0_u32, u32::saturating_add);
            if step_secs > 0 {
                cook_minutes = u16::try_from(step_secs.div_ceil(60)).unwrap_or(30);
            }
        }
        // Sin tiempos en la página ni en los pasos, el total queda en 0: no se sabe.
        if prep_minutes == 0 && cook_minutes > 0 {
            let est = ingredients.len().saturating_mul(2).clamp(5, 30);
            prep_minutes = u16::try_from(est).unwrap_or(10);
        }
    }
    // Una receta cuyos dos tiempos suman más de lo que admite `RecipeDocV1::validate` (curados,
    // fermentaciones) se importa con el mayor de los dos reducido.
    let (prep_minutes, cook_minutes) = fit_phase_minutes_to_total(prep_minutes, cook_minutes);

    let explicit_category = node
        .get("recipeCategory")
        .and_then(value_to_clean_string)
        .and_then(|s| map_schema_category(&s));

    let category = explicit_category
        .unwrap_or_else(|| infer_category_from_recipe(&title, &ingredients, &steps, catalog));
    let flavors = infer_flavors_from_ingredients(&ingredients, catalog);
    let difficulty = infer_difficulty_from_recipe(
        &ingredients,
        &steps,
        prep_minutes.saturating_add(cook_minutes),
    );

    let doc = RecipeDocV1 {
        schema_version: RECIPE_SCHEMA_VERSION_V1,
        id: new_uuid_v7(),
        title,
        author_note,
        servings_base,
        prep_minutes,
        cook_minutes,
        difficulty,
        category,
        flavors,
        ingredients,
        steps,
    };

    doc.validate()?;
    Ok(doc)
}

/// Parsea duraciones ISO-8601 de `schema.org` (`PT25M`, `PT1H30M`, `P0DT0H45M0S`, `PT90S`) a minutos.
/// Una duración de más de 65.535 minutos (unos 45 días) se devuelve como 65.535.
pub fn parse_iso8601_duration(raw: &str) -> Option<u16> {
    let rx = importer_regexes().ok()?;
    parse_iso8601_inner(raw, rx)
}

fn parse_iso8601_duration_minutes(raw: &str, rx: &ImporterRegexes) -> Option<u16> {
    parse_iso8601_inner(raw, rx)
}

fn parse_iso8601_inner(raw: &str, rx: &ImporterRegexes) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cap = rx.iso_duration.captures(trimmed)?;
    let days: u32 = cap
        .get(1)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    let hours: u32 = cap
        .get(2)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    let mins: u32 = cap
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    let secs: f64 = cap
        .get(4)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0.0);

    let extra_min = if secs > 0.0 {
        (secs / 60.0).ceil() as u32
    } else {
        0
    };
    let total = days
        .saturating_mul(1440)
        .saturating_add(hours.saturating_mul(60))
        .saturating_add(mins)
        .saturating_add(extra_min);

    if total == 0 {
        None
    } else {
        Some(u16::try_from(total).unwrap_or(u16::MAX))
    }
}

fn parse_recipe_yield(val: &Value, rx: &ImporterRegexes) -> Option<u8> {
    match val {
        Value::Number(n) => {
            let v = n.as_u64()?;
            let clamped = u8::try_from(v).ok()?;
            if (1..=100).contains(&clamped) {
                Some(clamped)
            } else {
                None
            }
        }
        Value::String(s) => {
            let cap = rx.first_integer.captures(s)?;
            let v: u8 = cap.get(1)?.as_str().parse().ok()?;
            if (1..=100).contains(&v) {
                Some(v)
            } else {
                None
            }
        }
        Value::Array(arr) => {
            // Priorizar cadenas explícitas ("4 raciones") o el primer entero válido
            for item in arr {
                if let Some(v) = parse_recipe_yield(item, rx) {
                    return Some(v);
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_schema_ingredients(node: &Value) -> Vec<String> {
    let Some(val) = node
        .get("recipeIngredient")
        .or_else(|| node.get("ingredients"))
    else {
        return Vec::new();
    };

    match val {
        Value::Array(arr) => arr
            .iter()
            .filter_map(value_to_clean_string)
            .filter(|s| !s.is_empty())
            .collect(),
        Value::String(s) => clean_html_fragment(s)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn extract_schema_instructions(node: &Value) -> Vec<String> {
    let Some(val) = node.get("recipeInstructions") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_instruction_items(val, &mut out);
    out
}

fn collect_instruction_items(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::String(s) => {
            // Si contiene etiquetas <li> o <p>, extraer cada bloque por separado
            if s.contains("<li") || s.contains("<p") || s.contains("<br") {
                let normalized_breaks = s
                    .replace("<br>", "\n")
                    .replace("<br/>", "\n")
                    .replace("<br />", "\n")
                    .replace("</p>", "\n")
                    .replace("</li>", "\n");
                let frag = Html::parse_fragment(&normalized_breaks);
                let text = frag.root_element().text().collect::<Vec<_>>().join("");
                for line in text.lines() {
                    let clean = decode_html_entities(line).trim().to_string();
                    if !clean.is_empty() {
                        out.push(clean);
                    }
                }
            } else {
                for line in s.lines() {
                    let clean = clean_html_fragment(line);
                    if !clean.is_empty() {
                        out.push(clean);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_instruction_items(item, out);
            }
        }
        Value::Object(map) => {
            // HowToSection -> recorrer `itemListElement`
            if let Some(sub_list) = map.get("itemListElement") {
                collect_instruction_items(sub_list, out);
                return;
            }
            // HowToStep -> `text` (o `description` / `name` como respaldo)
            if let Some(text_val) = map
                .get("text")
                .or_else(|| map.get("description"))
                .or_else(|| map.get("name"))
            {
                if let Some(s) = value_to_clean_string(text_val) {
                    if !s.is_empty() {
                        out.push(s);
                    }
                }
            }
        }
        _ => {}
    }
}

fn map_schema_category(raw: &str) -> Option<DishCategory> {
    let norm = normalize_search_text(raw);
    if norm.is_empty() {
        return None;
    }
    for kw in [
        "postre",
        "postres",
        "dessert",
        "desserts",
        "reposteria",
        "dulce",
        "sweet",
        "baking",
    ] {
        if norm.contains(kw) {
            return Some(DishCategory::Dessert);
        }
    }
    for kw in ["sopa", "sopas", "crema", "cremas", "soup", "soups", "caldo"] {
        if norm.contains(kw) {
            return Some(DishCategory::Soup);
        }
    }
    for kw in [
        "salsa",
        "salsas",
        "sauce",
        "sauces",
        "aderezo",
        "dip",
        "condimento",
    ] {
        if norm.contains(kw) {
            return Some(DishCategory::Sauce);
        }
    }
    for kw in [
        "bebida", "bebidas", "drink", "drinks", "beverage", "coctel", "cocktail",
    ] {
        if norm.contains(kw) {
            return Some(DishCategory::Drink);
        }
    }
    for kw in [
        "entrante",
        "entrantes",
        "aperitivo",
        "tapa",
        "tapas",
        "starter",
        "appetizer",
        "ensalada",
        "salad",
    ] {
        if norm.contains(kw) {
            return Some(DishCategory::Starter);
        }
    }
    for kw in [
        "principal",
        "plato principal",
        "main",
        "main course",
        "dinner",
        "almuerzo",
        "comida",
        "guiso",
    ] {
        if norm.contains(kw) {
            return Some(DishCategory::Main);
        }
    }
    None
}

fn value_to_clean_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => Some(clean_html_fragment(s)),
        Value::Array(arr) => {
            let joined = arr
                .iter()
                .filter_map(Value::as_str)
                .map(clean_html_fragment)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            if joined.is_empty() {
                None
            } else {
                Some(joined)
            }
        }
        _ => None,
    }
}

fn clean_html_fragment(raw: &str) -> String {
    let decoded_once = decode_html_entities(raw);
    let stripped = if decoded_once.contains('<') && decoded_once.contains('>') {
        let frag = Html::parse_fragment(&decoded_once);
        frag.root_element().text().collect::<Vec<_>>().join(" ")
    } else {
        decoded_once
    };
    let decoded_twice = decode_html_entities(&stripped);
    decoded_twice
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_html_entities(input: &str) -> String {
    let mut s = input.to_string();
    for (ent, rep) in [
        ("&nbsp;", " "),
        ("&#160;", " "),
        ("&amp;", "&"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&#8217;", "'"),
        ("&#8220;", "\""),
        ("&#8221;", "\""),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&deg;", "º"),
        ("&#176;", "º"),
        ("&ordm;", "º"),
        ("&frac12;", "1/2"),
        ("&frac14;", "1/4"),
        ("&frac34;", "3/4"),
        ("&aacute;", "á"),
        ("&eacute;", "é"),
        ("&iacute;", "í"),
        ("&oacute;", "ó"),
        ("&uacute;", "ú"),
        ("&Aacute;", "Á"),
        ("&Eacute;", "É"),
        ("&Iacute;", "Í"),
        ("&Oacute;", "Ó"),
        ("&Uacute;", "Ú"),
        ("&ntilde;", "ñ"),
        ("&Ntilde;", "Ñ"),
        ("&uuml;", "ü"),
    ] {
        if s.contains(ent) {
            s = s.replace(ent, rep);
        }
    }
    s
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let truncated: String = s.chars().take(max_chars).collect();
    format!("{}…", truncated.trim_end())
}

// ============================================================================
// LIMPIADOR DE SALIDA OCR (TEXTO CRUDO + BLOQUES ESPACIALES 2 COLUMNAS)
// ============================================================================

/// Limpia texto OCR crudo antes de enviarlo al asistente local del SO o a `crates/heuristic-nlp`:
/// - Une palabras cortadas por guion de final de línea (`"cucha-\nrada"` -> `"cucharada"`).
/// - Corrige ligaduras tipográficas (`ﬁ`, `ﬂ`), fracciones OCR (`l/2`, `I/4`) y letras `O` leídas por `0`
///   en temperaturas (`18OºC` -> `180ºC`) y gramos (`25O g` -> `250 g`).
/// - Elimina cabeceras/pies de página de escaneo y colapsa líneas vacías repetidas.
pub fn clean_raw_ocr_text(raw: &str) -> String {
    let mut s = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('ﬁ', "fi")
        .replace('ﬂ', "fl")
        .replace('\u{00AD}', "") // soft hyphen
        .replace('\u{00A0}', " ");

    // Unir palabras partidas por guion al final de línea ("cucha-\nrada" -> "cucharada")
    let raw_lines: Vec<&str> = s.lines().collect();
    let mut merged_lines: Vec<String> = Vec::with_capacity(raw_lines.len());
    let mut idx = 0;
    while idx < raw_lines.len() {
        let current = raw_lines[idx].trim();
        if current.ends_with('-') && idx + 1 < raw_lines.len() {
            let without_hyphen = current.trim_end_matches('-');
            let next_trimmed = raw_lines[idx + 1].trim_start();
            let prev_ends_alpha = without_hyphen
                .chars()
                .last()
                .is_some_and(char::is_alphabetic);
            let next_starts_lower = next_trimmed.chars().next().is_some_and(char::is_lowercase);
            if prev_ends_alpha && next_starts_lower {
                merged_lines.push(format!("{without_hyphen}{next_trimmed}"));
                idx += 2;
                continue;
            }
        }
        merged_lines.push(current.to_string());
        idx += 1;
    }
    s = merged_lines.join("\n");

    for (bad, good) in [
        ("l/2", "1/2"),
        ("I/2", "1/2"),
        ("|/2", "1/2"),
        ("l/4", "1/4"),
        ("I/4", "1/4"),
        ("½", " 1/2 "),
        ("¼", " 1/4 "),
        ("¾", " 3/4 "),
    ] {
        if s.contains(bad) {
            s = s.replace(bad, good);
        }
    }

    if let Ok(rx) = importer_regexes() {
        s = rx
            .ocr_temp_zero_fix
            .replace_all(&s, "${1}0${2}")
            .into_owned();
        s = rx
            .ocr_gram_zero_fix
            .replace_all(&s, "${1}0 ${2}")
            .into_owned();
    }

    let mut clean_lines = Vec::new();
    let mut prev_empty = true;
    for line in s.lines() {
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            if !prev_empty {
                clean_lines.push(String::new());
                prev_empty = true;
            }
            continue;
        }
        if is_page_artifact(&collapsed) {
            continue;
        }
        clean_lines.push(collapsed);
        prev_empty = false;
    }

    while clean_lines.last().is_some_and(String::is_empty) {
        clean_lines.pop();
    }

    clean_lines.join("\n")
}

/// Reconstruye el orden de lectura lógico a partir de bloques espaciales OCR `(x, y, width, height)`
/// detectando automáticamente diseños de libros de cocina a dos columnas (ej. columna izquierda de
/// ingredientes y columna derecha de preparación) para no mezclar líneas a la misma altura `y` (`SPEC.md` §6.1).
pub fn reassemble_spatial_ocr_blocks(blocks: &[OcrTextBlock]) -> String {
    let valid: Vec<&OcrTextBlock> = blocks
        .iter()
        .filter(|b| !b.text.trim().is_empty())
        .collect();
    if valid.is_empty() {
        return String::new();
    }

    let min_x = valid.iter().map(|b| b.x).fold(f32::INFINITY, f32::min);
    let max_right = valid
        .iter()
        .map(|b| b.x + b.width.max(0.0))
        .fold(f32::NEG_INFINITY, f32::max);
    let page_span = (max_right - min_x).max(1.0);
    let mid_x = min_x + page_span * 0.48;

    let mut header_blocks = Vec::new();
    let mut left_col = Vec::new();
    let mut right_col = Vec::new();

    for &b in &valid {
        let right_edge = b.x + b.width.max(0.0);
        let spans_across = b.width > page_span * 0.62
            || (b.x < mid_x - page_span * 0.08 && right_edge > mid_x + page_span * 0.12);
        if spans_across {
            header_blocks.push(b);
        } else if b.x < mid_x {
            left_col.push(b);
        } else {
            right_col.push(b);
        }
    }

    let sort_by_y_then_x = |list: &mut Vec<&OcrTextBlock>| {
        list.sort_by(|a, b| {
            a.y.partial_cmp(&b.y)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
        });
    };

    // Si realmente hay dos columnas pobladas (>=2 bloques a cada lado), leer cabecera superior -> columna izquierda -> columna derecha -> pie
    let is_two_column = left_col.len() >= 2 && right_col.len() >= 2;
    let mut ordered_texts = Vec::with_capacity(valid.len());

    if is_two_column {
        let first_col_y = left_col
            .iter()
            .chain(right_col.iter())
            .map(|b| b.y)
            .fold(f32::INFINITY, f32::min);

        let mut top_headers: Vec<&OcrTextBlock> = header_blocks
            .iter()
            .copied()
            .filter(|b| b.y <= first_col_y)
            .collect();
        let mut bottom_footers: Vec<&OcrTextBlock> = header_blocks
            .into_iter()
            .filter(|b| b.y > first_col_y)
            .collect();

        sort_by_y_then_x(&mut top_headers);
        sort_by_y_then_x(&mut left_col);
        sort_by_y_then_x(&mut right_col);
        sort_by_y_then_x(&mut bottom_footers);

        for b in top_headers
            .into_iter()
            .chain(left_col)
            .chain(right_col)
            .chain(bottom_footers)
        {
            ordered_texts.push(b.text.as_str());
        }
    } else {
        let mut all = valid;
        sort_by_y_then_x(&mut all);
        for b in all {
            ordered_texts.push(b.text.as_str());
        }
    }

    clean_raw_ocr_text(&ordered_texts.join("\n"))
}

fn is_page_artifact(line: &str) -> bool {
    let norm = normalize_search_text(line);
    if norm.starts_with("pag ") || norm.starts_with("pagina ") {
        let rest = norm
            .trim_start_matches("pagina ")
            .trim_start_matches("pag ");
        if rest.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    line.chars().all(|c| c.is_ascii_digit())
}
