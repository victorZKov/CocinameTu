//! Repaso de una receta escrita o dictada: ordena el texto, sugiere lo que falta y avisa de lo que no
//! cuadra (`SPEC.md` §6.7). Todo sale de reglas y de una tabla de cantidades caseras; no hay modelo.
//!
//! Nada que añada información se aplica solo: la persona acepta cada sugerencia.

use recetario_domain::{normalize_search_text, CulinaryRole, FoodCatalogEntry};
use recetario_nutrition::FoodCatalogIndex;
use serde::{Deserialize, Serialize};

use crate::dictation::{has_amount, is_cooking_verb};
use crate::{parse_ingredient_line, parse_step_instruction, WrittenField, WrittenRecipe};

/// Lista en la que se aplica una sugerencia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionPlace {
    Ingredients,
    Steps,
}

/// Cambio propuesto en una línea. Con `before` vacío se añade una línea nueva.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub place: SuggestionPlace,
    pub before: String,
    pub after: String,
    /// Por qué se propone, si no se ve a simple vista.
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeReview {
    /// La misma receta con el texto ordenado: mayúsculas, puntos, viñetas y líneas repetidas.
    pub tidy: WrittenRecipe,
    /// `tidy` cambia algo.
    pub untidy: bool,
    pub suggestions: Vec<Suggestion>,
    /// Lo que no cuadra y solo la persona puede resolver.
    pub advice: Vec<String>,
    /// Casillas obligatorias en blanco.
    pub blank: Vec<WrittenField>,
}

/// Cantidad habitual por persona en una cocina de casa.
#[derive(Debug, Clone, Copy)]
enum Usual {
    Grams(f64),
    Millilitres(f64),
    /// Piezas enteras por persona.
    Pieces(f64),
    /// Medida con nombre por persona: `("cucharada", "cucharadas", 0.5)`.
    Spoons(&'static str, &'static str, f64),
    /// No depende de cuántos sean.
    Fixed(&'static str),
    ToTaste,
}

struct Dish {
    sweet: bool,
    soup: bool,
    bechamel: bool,
    has_rice: bool,
    has_legumes: bool,
    omelette: bool,
    salted: bool,
    fries: bool,
    people: f64,
}

const LEGUMES: &[&str] = &[
    "garbanzos_secos",
    "lentejas",
    "alubias_blancas",
    "alubias_pintas",
];

const SWEET_TITLES: &[&str] = &[
    "bizcocho",
    "tarta",
    "flan",
    "galleta",
    "magdalena",
    "natillas",
    "arroz con leche",
    "torrija",
    "bunuelo",
    "rosquilla",
    "helado",
    "mousse",
    "brownie",
    "crema catalana",
    "pastel de manzana",
    "pastel de chocolate",
    "pastel de queso",
    "compota",
    "mermelada",
    "sorbete",
    "roscon",
    "pestino",
    "leche frita",
    "cuajada",
    "batido",
    "crepe",
    "tortitas",
    "postre",
    "dulce",
];

const SOUP_TITLES: &[&str] = &[
    "sopa",
    "caldo",
    "crema de",
    "pure",
    "gazpacho",
    "salmorejo",
    "consome",
    "ajoblanco",
];

impl Dish {
    fn of(fields: &WrittenRecipe, catalog: &FoodCatalogIndex) -> Self {
        let title = format!(" {} ", normalize_search_text(&fields.title));
        let steps = normalize_search_text(&fields.steps);
        let foods: Vec<&str> = lines(&fields.ingredients)
            .filter_map(|line| catalog.resolve_food(line))
            .map(|food| food.food_id.as_str())
            .collect();
        let has = |ids: &[&str]| foods.iter().any(|food| ids.contains(food));
        let named = |names: &[&str]| names.iter().any(|name| title.contains(name));
        let savoury = has(&[
            "cebolla",
            "ajo",
            "caldo_pollo",
            "caldo_pescado",
            "pimienta_negra",
        ]);
        Self {
            sweet: named(SWEET_TITLES)
                || (!savoury
                    && has(&[
                        "azucar",
                        "azucar_moreno",
                        "chocolate_negro",
                        "cacao_polvo",
                        "vainilla",
                    ])
                    && has(&["huevo", "leche_entera", "harina_trigo", "nata_montar"])),
            soup: named(SOUP_TITLES),
            bechamel: named(&["croqueta", "bechamel", "besamel", "canelon", "lasana"]),
            has_rice: has(&["arroz_redondo", "arroz_integral"]),
            has_legumes: has(LEGUMES),
            omelette: named(&["tortilla", "revuelto"]),
            salted: title.contains(" a la sal ")
                || steps.contains("salmuera")
                || steps.contains("cubr") && steps.contains(" sal"),
            fries: has_stem(&steps, &["frei", "frie", "frit"]),
            people: f64::from(fields.servings.max(1)),
        }
    }
}

fn usual_amount(food: &FoodCatalogEntry, dish: &Dish) -> Usual {
    use Usual::{Fixed, Grams, Millilitres, Pieces, Spoons, ToTaste};
    let teaspoon = |n| Spoons("cucharadita", "cucharaditas", n);
    let spoon = |n| Spoons("cucharada", "cucharadas", n);
    match food.food_id.as_str() {
        "sal" | "pimienta_negra" | "agua" | "oregano" | "nuez_moscada" | "albahaca"
        | "cilantro" => ToTaste,
        "perejil" => Fixed("1 ramita"),
        "romero" | "tomillo" => Fixed("1 ramita"),
        "laurel" => Fixed("1 hoja"),
        "azafran" => Fixed("Unas hebras"),
        "guindilla" | "nora" => Fixed("1"),
        "levadura_quimica" => Fixed("1 sobre"),
        "levadura_fresca" => Grams(6.0),
        "bicarbonato" | "vainilla" => Fixed("1 cucharadita"),
        "canela" if dish.has_rice || !dish.sweet => Fixed("1 rama"),
        "canela" => Fixed("1 cucharadita"),
        "pimenton_dulce" | "pimenton_picante" | "comino" | "mostaza" => teaspoon(0.25),

        "aceite_oliva_suave" | "aceite_girasol" | "aove" if dish.sweet => Millilitres(25.0),
        "aove" | "aceite_oliva_suave" | "aceite_girasol" => spoon(0.75),
        "aceite_sesamo" | "salsa_soja" | "vinagre_jerez" => spoon(0.5),
        "mayonesa" => spoon(1.0),
        "mantequilla" | "margarina" | "manteca_cerdo" if dish.sweet => Grams(30.0),
        "mantequilla" | "margarina" | "manteca_cerdo" if dish.bechamel => Grams(20.0),
        "mantequilla" | "margarina" | "manteca_cerdo" => Grams(10.0),
        "panceta" | "chorizo" | "morcilla" | "lomo_embuchado" => Grams(40.0),
        "jamon_serrano" => Grams(30.0),
        "almendras" | "nueces" | "pinones" | "avellanas" | "cacahuetes" => Grams(20.0),
        "semillas_sesamo" => spoon(0.25),

        "huevo" if dish.omelette => Pieces(1.5),
        "huevo" if dish.sweet => Pieces(0.75),
        "huevo" if dish.bechamel => Pieces(0.5),
        "huevo" | "yema_huevo" | "clara_huevo" => Pieces(1.0),
        "garbanzos_cocidos" | "lentejas_cocidas" => Grams(200.0),
        id if LEGUMES.contains(&id) => Grams(80.0),
        "soja_texturizada" => Grams(40.0),
        "tofu" => Grams(125.0),
        "mejillones" | "almejas" => Grams(250.0),
        "gambas" | "cigalas" => Grams(125.0),
        "atun_conserva" => Grams(50.0),
        "carne_picada" => Grams(125.0),
        "pollo_troceado" | "conejo" | "costillas_cerdo" => Grams(250.0),

        "azucar" | "azucar_moreno" if dish.sweet => Grams(45.0),
        "azucar" | "azucar_moreno" => Fixed("1 cucharadita"),
        "azucar_glas" => spoon(0.5),
        "miel" => spoon(0.5),
        "chocolate_negro" => Grams(40.0),
        "cacao_polvo" => spoon(0.5),
        "leche_condensada" => Grams(60.0),
        "pasas" => Grams(15.0),

        "harina_trigo" | "harina_fuerza" | "harina_integral" | "harina_almendra" if dish.sweet => {
            Grams(60.0)
        }
        "harina_fuerza" => Grams(125.0),
        "harina_trigo" | "harina_integral" if dish.bechamel => Grams(20.0),
        "harina_trigo" | "harina_integral" => spoon(0.5),
        "harina_garbanzo" => Grams(40.0),
        "maicena" => spoon(0.25),
        "pan_rallado" => Grams(25.0),
        "pan" | "barra_pan" => Grams(60.0),
        "copos_avena" => Grams(40.0),
        "arroz_redondo" | "arroz_integral" if dish.sweet => Grams(45.0),
        "arroz_redondo" | "arroz_integral" | "fideos" | "macarrones" if dish.soup => Grams(30.0),
        "arroz_redondo" | "arroz_integral" if dish.has_legumes => Grams(25.0),
        "arroz_redondo" | "arroz_integral" | "cuscus" => Grams(80.0),
        "fideos" | "macarrones" => Grams(90.0),
        "masa_hojaldre" | "masa_empanada" => Fixed("1 lámina"),

        "leche_entera"
        | "leche_semidesnatada"
        | "leche_desnatada"
        | "bebida_avena"
        | "leche_almendra" => match dish {
            Dish {
                sweet: true,
                has_rice: true,
                ..
            } => Millilitres(250.0),
            Dish { sweet: true, .. } => Millilitres(100.0),
            Dish { bechamel: true, .. } => Millilitres(200.0),
            _ => Millilitres(50.0),
        },
        "nata_montar" | "nata_cocinar" | "leche_evaporada" | "leche_coco" => Millilitres(50.0),
        "yogur_natural" | "yogur_griego" if dish.sweet => Fixed("1"),
        "yogur_natural" | "yogur_griego" => Pieces(0.5),
        "queso_crema" | "requeson" => Grams(60.0),
        "queso_manchego" => Grams(40.0),
        "queso_rallado" | "queso_parmesano" => Grams(25.0),

        "caldo_pollo" | "caldo_pescado" | "caldo_verduras" if dish.soup => Millilitres(300.0),
        "caldo_pollo" | "caldo_pescado" | "caldo_verduras" if dish.has_rice => Millilitres(200.0),
        "caldo_pollo" | "caldo_pescado" | "caldo_verduras" => Millilitres(100.0),
        "vino_blanco" | "vino_tinto" | "vino_jerez" => Millilitres(40.0),

        "ajo" => Spoons("diente", "dientes", 0.5),
        "cebolla" | "pimiento_rojo" | "pimiento_verde" | "limon" => Pieces(0.25),
        "cebolleta" | "puerro" | "zanahoria" | "calabacin" | "berenjena" | "pepino" | "apio" => {
            Pieces(0.5)
        }
        "pimiento_piquillo" => Pieces(3.0),
        "alcachofa" => Pieces(2.0),
        "patata" | "boniato" | "tomate" | "manzana" | "naranja" | "melocoton" | "platano" => {
            Pieces(1.0)
        }
        "tomate_triturado" | "tomate_frito" => Grams(75.0),
        "espinacas" | "acelgas" | "judias_verdes" | "calabaza" | "coliflor" | "brocoli"
        | "repollo" => Grams(200.0),
        "esparragos" | "fresas" => Grams(125.0),
        "guisantes" | "champinon" => Grams(75.0),
        "lechuga" => Pieces(0.25),
        "aceitunas" => Grams(20.0),

        _ => match food.culinary_role {
            CulinaryRole::Protein => Grams(175.0),
            CulinaryRole::Vegetable => Grams(100.0),
            CulinaryRole::Flour => Grams(60.0),
            CulinaryRole::Dairy => Grams(40.0),
            CulinaryRole::Liquid => Millilitres(75.0),
            CulinaryRole::Sweetener => spoon(0.5),
            CulinaryRole::Fat => spoon(0.5),
            CulinaryRole::Spice => ToTaste,
        },
    }
}

/// Cantidad redonda, de las que se pesan en una cocina.
fn round_amount(value: f64) -> f64 {
    let step = match value {
        v if v < 50.0 => 5.0,
        v if v < 250.0 => 10.0,
        v if v < 1_000.0 => 50.0,
        _ => 100.0,
    };
    ((value / step).round() * step).max(step)
}

fn spanish_number(value: f64) -> String {
    format!("{value:.1}")
        .trim_end_matches(".0")
        .replace('.', ",")
}

/// Piezas o cucharadas: la mitad solo tiene sentido por debajo de una.
fn whole(value: f64) -> f64 {
    (value - 0.001).ceil().max(1.0)
}

fn plural(word: &str) -> String {
    let Some(last) = word.chars().last() else {
        return String::new();
    };
    match last {
        's' => word.to_string(),
        'z' => format!("{}ces", &word[..word.len() - 1]),
        'a' | 'e' | 'i' | 'o' | 'u' | 'é' | 'á' | 'ó' => format!("{word}s"),
        _ => {
            // «limón» pierde la tilde al hacerse «limones».
            let mut stem: Vec<char> = word.chars().collect();
            if let Some(vowel) = stem.len().checked_sub(2).and_then(|i| stem.get_mut(i)) {
                *vowel = match *vowel {
                    'á' => 'a',
                    'é' => 'e',
                    'í' => 'i',
                    'ó' => 'o',
                    'ú' => 'u',
                    other => other,
                };
            }
            format!("{}es", stem.into_iter().collect::<String>())
        }
    }
}

/// Plural del nombre y de los adjetivos que lo siguen: «cebolla morada muy picada» → «cebollas moradas
/// muy picada» no; se para en la primera palabra que no concuerda.
fn plural_phrase(text: &str) -> String {
    let mut agreeing = true;
    text.split(' ')
        .map(|word| {
            agreeing &= !matches!(
                normalize_search_text(word).as_str(),
                "de" | "del" | "para" | "muy" | "en" | "a" | "al" | "sin" | "con" | "y" | "o" | ""
            );
            if agreeing {
                plural(word)
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn lowercase_first(text: &str) -> String {
    let mut chars = text.chars();
    match (chars.next(), chars.clone().next()) {
        // Las siglas («AOVE») se quedan como están.
        (Some(_), Some(second)) if second.is_uppercase() => text.to_string(),
        (Some(first), _) => first.to_lowercase().chain(chars).collect(),
        (None, _) => String::new(),
    }
}

fn uppercase_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Línea con su cantidad: «Harina» → «250 g de harina».
fn with_amount(line: &str, food: &FoodCatalogEntry, dish: &Dish) -> String {
    let name = lowercase_first(line.trim_end_matches(['.', ',', ' ']));
    let people = dish.people;
    if dish.fries
        && food.food_id.starts_with("a")
        && normalize_search_text(&name).starts_with("aceite")
    {
        return format!("{} para freír", uppercase_first(&name));
    }
    // «cáscara de limón» → «cáscara de 1 limón».
    if let Some((part, whole_food)) = name.split_once(" de ") {
        let part_of = ["cascara", "ralladura", "piel", "zumo", "corteza"];
        if part_of.contains(&normalize_search_text(part).as_str()) {
            return format!("{} de 1 {whole_food}", uppercase_first(part));
        }
    }
    match usual_amount(food, dish) {
        Usual::Grams(each) => {
            let total = round_amount(each * people);
            if total >= 1_000.0 {
                format!("{} kg de {name}", spanish_number(total / 1_000.0))
            } else {
                format!("{total:.0} g de {name}")
            }
        }
        Usual::Millilitres(each) => {
            let total = round_amount(each * people);
            if total >= 1_000.0 {
                let unit = if total < 1_050.0 { "litro" } else { "litros" };
                format!("{} {unit} de {name}", spanish_number(total / 1_000.0))
            } else {
                format!("{total:.0} ml de {name}")
            }
        }
        Usual::Pieces(each) => {
            let count = whole(each * people);
            // Quien ha dicho «cebollas» no quería una.
            let said_plural = name
                .split(' ')
                .next()
                .is_some_and(|word| word.ends_with('s'));
            let count = if said_plural { count.max(2.0) } else { count };
            if count > 1.0 {
                format!("{count:.0} {}", plural_phrase(&name))
            } else {
                format!("1 {name}")
            }
        }
        Usual::Spoons(one, many, each) => {
            let count = whole(each * people);
            let name = if food.food_id == "ajo" && name == "ajos" {
                "ajo".to_string()
            } else {
                name
            };
            format!(
                "{count:.0} {} de {name}",
                if count > 1.0 { many } else { one }
            )
        }
        Usual::Fixed(amount) => {
            let counted = amount == "1";
            format!("{amount} {}{name}", if counted { "" } else { "de " })
        }
        Usual::ToTaste => format!("{} al gusto", uppercase_first(&name)),
    }
}

/// Gramos habituales para toda la receta, para comparar con lo que se ha dicho.
fn usual_grams(food: &FoodCatalogEntry, dish: &Dish) -> Option<f64> {
    let each = match usual_amount(food, dish) {
        Usual::Grams(grams) => grams,
        Usual::Millilitres(ml) => ml * food.density_g_per_ml,
        Usual::Pieces(count) => count * food.avg_unit_weight_g?,
        Usual::Spoons("cucharada", _, count) => count * 13.0,
        Usual::Spoons("cucharadita", _, count) => count * 4.0,
        Usual::Spoons(_, _, count) => count * 6.0,
        Usual::Fixed(_) => return None,
        Usual::ToTaste if food.food_id == "agua" => return None,
        Usual::ToTaste => 3.0,
    };
    Some(each * dish.people)
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty())
}

fn one_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Quita viñetas y numeración: «- sal», «3) Cocer», «2. Cocer». «2 huevos» se queda igual.
fn without_bullet(line: &str) -> &str {
    let line = line.trim_start_matches(['-', '*', '•', '·', '–', ' ']);
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if (1..=2).contains(&digits) {
        let rest = &line[digits..];
        let after = rest.strip_prefix(['.', ')', 'º', '-']).map(str::trim_start);
        if let Some(after) = after {
            if after.chars().next().is_some_and(char::is_alphabetic) {
                return after;
            }
        }
    }
    line
}

fn push_new(out: &mut Vec<String>, line: String) {
    let key = normalize_search_text(&line);
    if !key.is_empty() && !out.iter().any(|seen| normalize_search_text(seen) == key) {
        out.push(line);
    }
}

/// Frases de un paso largo. Un punto entre cifras («1.5») no separa.
fn sentences(line: &str) -> Vec<&str> {
    const LONG_STEP: usize = 140;
    if line.chars().count() <= LONG_STEP {
        return vec![line];
    }
    line.split_inclusive(". ")
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

/// Ordena el texto sin cambiar lo que dice.
#[must_use]
pub fn tidy_recipe(fields: &WrittenRecipe) -> WrittenRecipe {
    let mut ingredients = Vec::new();
    for line in lines(&fields.ingredients) {
        let text = one_space(without_bullet(line));
        let text = text.trim_end_matches(['.', ',', ';']);
        push_new(&mut ingredients, uppercase_first(text));
    }
    let mut steps: Vec<String> = Vec::new();
    for line in lines(&fields.steps) {
        for part in sentences(without_bullet(line)) {
            let text = one_space(part);
            let text = text.trim_end_matches([',', ';', ' ']);
            let closed = text.ends_with(['.', '!', '?', '…', ':', ')']);
            let text = format!("{}{}", uppercase_first(text), if closed { "" } else { "." });
            // Repetir un paso puede ser a propósito («Remover.»): solo se quita si va seguido.
            if steps.last() != Some(&text) {
                steps.push(text);
            }
        }
    }
    WrittenRecipe {
        title: uppercase_first(one_space(&fields.title).trim_end_matches(['.', ','])),
        servings: fields.servings,
        ingredients: ingredients.join("\n"),
        steps: steps.join("\n"),
        note: uppercase_first(fields.note.trim()),
    }
}

/// Cómo se cocina en un paso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Boil,
    Oven,
    Sweat,
}

fn has_stem(text: &str, stems: &[&str]) -> bool {
    text.split(' ')
        .any(|word| stems.iter().any(|stem| word.starts_with(stem)))
}

fn method_of(step: &str) -> Option<Method> {
    if has_stem(step, &["precal"]) {
        return None;
    }
    if has_stem(
        step,
        &["hornea", "hornee", "horno", "asar", "asa", "asas", "ase"],
    ) && !step
        .split(' ')
        .any(|word| word == "asado" || word == "asada")
    {
        return Some(Method::Oven);
    }
    if has_stem(
        step,
        &["cocer", "cuec", "coced", "coce", "hierv", "herv", "guisa"],
    ) {
        return Some(Method::Boil);
    }
    if has_stem(step, &["poch", "sofri", "sofre"]) {
        return Some(Method::Sweat);
    }
    None
}

fn oven_degrees(foods: &[&FoodCatalogEntry], dish: &Dish) -> u16 {
    let fish = ["merluza", "bacalao", "salmon", "sardinas", "dorada", "rape"];
    if !dish.sweet
        && foods.iter().any(|food| {
            fish.contains(&food.food_id.as_str()) || food.culinary_role == CulinaryRole::Vegetable
        })
        && !foods.iter().any(|food| food.food_id.contains("pollo"))
    {
        200
    } else {
        180
    }
}

/// Minutos habituales. Si un paso no nombra ningún alimento, manda el más lento de la receta.
fn usual_minutes(method: Method, foods: &[&FoodCatalogEntry], dish: &Dish) -> Option<u32> {
    if method == Method::Sweat {
        return Some(10);
    }
    let minutes = |food: &&FoodCatalogEntry| -> Option<u32> {
        let id = food.food_id.as_str();
        if method == Method::Oven {
            return match id {
                "pollo_troceado" | "costillas_cerdo" | "conejo" => Some(60),
                "cordero" => Some(90),
                "pechuga_pollo" | "pavo" | "lomo_cerdo" => Some(35),
                "merluza" | "bacalao" | "salmon" | "sardinas" | "dorada" | "rape" => Some(20),
                "patata" | "boniato" | "berenjena" | "calabaza" | "pimiento_rojo"
                | "pimiento_verde" => Some(40),
                _ => None,
            };
        }
        match id {
            "garbanzos_secos" => Some(120),
            "alubias_blancas" | "alubias_pintas" => Some(90),
            "lentejas" => Some(45),
            "ternera_guisar" | "cordero" => Some(90),
            "pulpo" | "costillas_cerdo" => Some(45),
            "pollo_troceado" | "conejo" => Some(40),
            "arroz_integral" => Some(40),
            "arroz_redondo" if dish.sweet => Some(40),
            "arroz_redondo" => Some(18),
            "patata" | "boniato" | "calabaza" | "zanahoria" | "judias_verdes" | "alcachofa" => {
                Some(25)
            }
            "fideos" | "macarrones" | "huevo" | "garbanzos_cocidos" | "lentejas_cocidas" => {
                Some(10)
            }
            "puerro" | "calabacin" | "acelgas" | "coliflor" | "repollo" => Some(20),
            "merluza" | "bacalao" | "rape" | "espinacas" | "brocoli" => Some(8),
            "gambas" | "cigalas" | "mejillones" | "almejas" => Some(4),
            _ => None,
        }
    };
    let slowest = foods.iter().filter_map(minutes).max();
    if method == Method::Oven && dish.sweet {
        return Some(35);
    }
    slowest
}

fn spoken_minutes(minutes: u32) -> String {
    match minutes {
        60 => "1 hora".to_string(),
        90 => "1 hora y media".to_string(),
        120 => "2 horas".to_string(),
        other => format!("{other} minutos"),
    }
}

fn add_to_step(step: &str, extra: &str) -> String {
    format!("{}{extra}.", step.trim_end_matches(['.', ' ', ',']))
}

/// Alimentos emparentados («pimiento rojo» y «pimiento verde», «huevo» y «yema de huevo»).
fn related(a: &str, b: &str) -> bool {
    let family = |id: &str| {
        if id == "aove" {
            "aceite".to_string()
        } else {
            id.to_string()
        }
    };
    let (a, b) = (family(a), family(b));
    a.split('_')
        .any(|part| b.split('_').any(|other| part == other))
}

fn names_everything(step: &str) -> bool {
    [
        " todo ",
        " todos ",
        " toda ",
        " todas ",
        " ingredientes ",
        " resto ",
        " demas ",
    ]
    .iter()
    .any(|word| step.contains(word))
}

fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} y {last}", first.join(", ")),
    }
}

/// Repasa la receta. Todas las líneas de las sugerencias son las de `fields` tal como están.
#[must_use]
pub fn review_recipe(fields: &WrittenRecipe, catalog: &FoodCatalogIndex) -> RecipeReview {
    let tidy = tidy_recipe(fields);
    let untidy = tidy != *fields;
    let dish = Dish::of(fields, catalog);
    let mut suggestions = Vec::new();
    let mut advice = Vec::new();
    let mut listed: Vec<(&str, &FoodCatalogEntry)> = Vec::new();

    for line in lines(&fields.ingredients) {
        let foods = foods_in(line, catalog, &dish);
        listed.extend(foods.iter().map(|food| (line, *food)));
        if has_amount(line) || left_open(line) {
            check_amount(line, catalog, &dish, &mut advice);
            continue;
        }
        let plain = without_bullet(line);
        match foods.as_slice() {
            [food] => suggestions.push(Suggestion {
                place: SuggestionPlace::Ingredients,
                before: line.to_string(),
                after: with_amount(plain, food, &dish),
                why: None,
            }),
            [_, ..] if foods.iter().all(|f| f.culinary_role == CulinaryRole::Spice) => {
                suggestions.push(Suggestion {
                    place: SuggestionPlace::Ingredients,
                    before: line.to_string(),
                    after: format!("{} al gusto", uppercase_first(plain)),
                    why: None,
                });
            }
            _ => advice.push(format!("¿Qué cantidad de {}?", lowercase_first(plain))),
        }
    }

    review_steps(
        fields,
        catalog,
        &dish,
        &listed,
        &mut suggestions,
        &mut advice,
    );
    suggest_forgotten(fields, catalog, &dish, &listed, &mut suggestions);
    RecipeReview {
        tidy,
        untidy,
        suggestions,
        advice,
        blank: fields.blank_fields(),
    }
}

/// Lo que la línea nombra. «Levadura» a secas es la de sobre en un dulce y la de panadero en una masa.
fn foods_in<'a>(
    line: &str,
    catalog: &'a FoodCatalogIndex,
    dish: &Dish,
) -> Vec<&'a FoodCatalogEntry> {
    let foods = catalog.resolve_all_foods(line);
    if foods.is_empty() && normalize_search_text(line).contains("levadura") {
        let id = if dish.sweet {
            "levadura_quimica"
        } else {
            "levadura_fresca"
        };
        return catalog.get_by_id(id).into_iter().collect();
    }
    foods
}

/// Líneas que ya están bien sin una cantidad: «aceite para freír», «perejil (opcional)».
fn left_open(line: &str) -> bool {
    let line = normalize_search_text(line);
    [
        "para freir",
        "para rebozar",
        "para decorar",
        "para servir",
        "para untar",
        "opcional",
        "cantidad suficiente",
        "unas ",
        "unos ",
        "un poco",
        "un chorr",
        "una pizca",
        "a ojo",
    ]
    .iter()
    .any(|words| line.contains(words))
}

/// Grados dichos en el paso, aunque sean imposibles.
fn degrees_in(step: &str) -> Option<u32> {
    let words: Vec<&str> = step.split_whitespace().collect();
    words.windows(2).find_map(|pair| {
        let [number, unit] = pair else { return None };
        ["grados", "grado", "c", "ºc", "º"]
            .contains(unit)
            .then(|| number.parse().ok())
            .flatten()
    })
}

fn check_amount(line: &str, catalog: &FoodCatalogIndex, dish: &Dish, advice: &mut Vec<String>) {
    const MANY_TIMES: f64 = 6.0;
    let Ok(items) = parse_ingredient_line(without_bullet(line), catalog) else {
        return;
    };
    let [item] = items.as_slice() else { return };
    let Some(food) = item
        .canonical_food_id
        .as_deref()
        .and_then(|id| catalog.get_by_id(id))
    else {
        return;
    };
    let (Some(grams), Some(usual)) = (item.normalized_grams, usual_grams(food, dish)) else {
        return;
    };
    let salt_crust = food.food_id == "sal" && dish.salted;
    // Por debajo de 30 g las diferencias son de gusto, no un error al hablar.
    let frying = dish.fries && (food.food_id == "aove" || food.food_id.starts_with("aceite_"));
    if grams > usual * MANY_TIMES && grams > 30.0 && !salt_crust && !frying {
        let people = match dish.people as u32 {
            1 => "1 persona".to_string(),
            n => format!("{n} personas"),
        };
        advice.push(format!("«{line}» parece mucho para {people}. ¿Está bien?"));
    } else if grams * 15.0 < usual && usual > 100.0 {
        advice.push(format!("«{line}» parece muy poco. ¿Está bien?"));
    }
}

fn review_steps(
    fields: &WrittenRecipe,
    catalog: &FoodCatalogIndex,
    dish: &Dish,
    listed: &[(&str, &FoodCatalogEntry)],
    suggestions: &mut Vec<Suggestion>,
    advice: &mut Vec<String>,
) {
    const HOURS_12: u32 = 12 * 60;
    let steps: Vec<(&str, String)> = lines(&fields.steps)
        .map(|line| (line, format!(" {} ", normalize_search_text(line))))
        .collect();
    let all_foods: Vec<&FoodCatalogEntry> = listed.iter().map(|(_, food)| *food).collect();
    let mut degrees_said = false;
    let mut served: Option<&str> = None;

    for (line, norm) in &steps {
        let Ok(parsed) = parse_step_instruction(1, line) else {
            continue;
        };
        let degrees = parsed
            .temperature_celsius
            .map(u32::from)
            .or_else(|| degrees_in(norm));
        if let Some(degrees) = degrees {
            degrees_said = true;
            if degrees > 260 {
                advice.push(format!(
                    "«{line}»: un horno de casa no suele pasar de 250 grados. ¿Está bien?"
                ));
            }
        }
        if has_stem(
            norm.trim(),
            &["servir", "sirve", "sirves", "servid", "emplat"],
        ) && norm.trim().split(' ').count() <= 5
        {
            served = Some(line);
            continue;
        }
        let Some(method) = method_of(norm.trim()) else {
            continue;
        };
        if let Some(early) = served.take() {
            advice.push(format!(
                "«{early}» va antes que «{line}». ¿Están los pasos en orden?"
            ));
        }
        let named = catalog.resolve_all_foods(line);
        // «Hervir la leche»: nombra algo que no tiene un tiempo propio, así que no se pregunta.
        let names_food = named
            .iter()
            .any(|food| food.culinary_role != CulinaryRole::Spice && food.food_id != "agua");
        let foods = if names_food { &named } else { &all_foods };
        let usual = usual_minutes(method, foods, dish);
        let mut extra = String::new();
        if method == Method::Oven && !degrees_said {
            extra = format!(" a {} grados", oven_degrees(foods, dish));
            degrees_said = true;
        }
        match parsed.timer_seconds.map(|seconds| seconds / 60) {
            Some(minutes) if method != Method::Sweat => {
                let too_long = minutes > HOURS_12
                    || usual.is_some_and(|usual| minutes > usual * 5 && minutes > 60);
                let too_short = usual.is_some_and(|usual| usual >= 40 && minutes * 5 < usual)
                    && !norm.contains(" olla ")
                    && !norm.contains(" presion ")
                    && !norm.contains(" expres ");
                if too_long {
                    advice.push(format!("«{line}» parece demasiado tiempo. ¿Está bien?"));
                } else if too_short {
                    advice.push(format!("«{line}» parece muy poco tiempo. ¿Está bien?"));
                }
            }
            Some(_) => {}
            None if norm.contains(" hasta ") || norm.contains(" cuando ") => {}
            None => match usual {
                Some(minutes) => {
                    extra = format!("{extra} durante unos {}", spoken_minutes(minutes));
                }
                None if names_food && method == Method::Boil => {}
                None => advice.push(format!("«{line}»: ¿cuánto tiempo?")),
            },
        }
        if !extra.is_empty() {
            suggestions.push(Suggestion {
                place: SuggestionPlace::Steps,
                before: (*line).to_string(),
                after: add_to_step(line, &extra),
                why: None,
            });
        }
    }

    for (line, norm) in &steps {
        if says_no_action(norm) {
            advice.push(format!("¿Qué hay que hacer en «{line}»?"));
        }
    }

    if steps.is_empty() || steps.iter().any(|(_, step)| names_everything(step)) {
        return;
    }
    let whole_text: String = steps.iter().map(|(_, step)| step.as_str()).collect();
    let in_steps = catalog.resolve_all_foods(&fields.steps);
    let mut unused: Vec<String> = Vec::new();
    for (line, food) in listed {
        let by_eye = food.culinary_role == CulinaryRole::Spice
            || food.food_id == "agua"
            || food.food_id == "aove"
            || food.food_id.starts_with("aceite");
        let first_word = normalize_search_text(&food.name_es);
        let stem: String = first_word.chars().take(5).collect();
        let mentioned = in_steps
            .iter()
            .any(|used| related(&used.food_id, &food.food_id))
            || whole_text.contains(&format!(" {stem}"))
            || group_named(&whole_text, food);
        let name = said_name(food, line).to_lowercase();
        if !by_eye && !mentioned && !unused.contains(&name) {
            unused.push(name);
        }
    }
    // Si faltan casi todos, los pasos están contados por encima: no es un olvido.
    if !unused.is_empty() && unused.len() * 2 <= listed.len() {
        advice.push(format!(
            "Los pasos no dicen cuándo se echa: {}.",
            joined(&unused)
        ));
    }
}

/// Un paso que empieza por un artículo o una preposición y no lleva ningún verbo.
fn says_no_action(step: &str) -> bool {
    let words: Vec<&str> = step.split_whitespace().collect();
    let starts_with_noun = words.first().is_some_and(|word| {
        [
            "el", "la", "los", "las", "un", "una", "unos", "unas", "de", "del", "mi",
        ]
        .contains(word)
    });
    let verb = |word: &&str| {
        is_cooking_verb(word)
            || word.len() > 3
                && [
                    "ar", "er", "ir", "ando", "iendo", "arlo", "arla", "erlo", "erla",
                ]
                .iter()
                .any(|ending| word.ends_with(ending))
    };
    starts_with_noun
        && words.len() > 2
        && !words.iter().any(verb)
        && method_of(step.trim()).is_none()
}

/// «la carne», «el pescado», «las verduras», «el marisco»…
fn group_named(steps: &str, food: &FoodCatalogEntry) -> bool {
    let words: &[&str] = match food.culinary_role {
        CulinaryRole::Vegetable => &[" verdura", " hortaliza", " sofrito", " fruta"],
        CulinaryRole::Protein => &[" carne", " pescado", " marisco", " legumbre", " embutido"],
        CulinaryRole::Flour => &[" pasta", " masa", " mezcla"],
        CulinaryRole::Dairy | CulinaryRole::Sweetener | CulinaryRole::Fat => &[" mezcla", " masa"],
        CulinaryRole::Liquid => &[" liquido", " caldo"],
        CulinaryRole::Spice => &[" especia"],
    };
    words.iter().any(|word| steps.contains(word))
}

/// El alimento con las palabras del paso: «tomate», no «tomate natural».
fn said_name(food: &FoodCatalogEntry, step: &str) -> String {
    let step = format!(" {} ", normalize_search_text(step));
    std::iter::once(&food.name_es)
        .chain(&food.aliases_es)
        .filter(|name| {
            let name = normalize_search_text(name);
            step.contains(&format!(" {name} ")) || step.contains(&format!(" {name}s "))
        })
        .max_by_key(|name| name.len())
        .cloned()
        .unwrap_or_else(|| {
            // «Tomate natural» en el catálogo, «tomate» en el paso.
            let first = food.name_es.split(' ').next().unwrap_or_default();
            if step.contains(&format!(" {}", normalize_search_text(first))) {
                first.to_string()
            } else {
                food.name_es.clone()
            }
        })
}

/// Ingredientes que se nombran en los pasos y no están en la lista.
fn suggest_forgotten(
    fields: &WrittenRecipe,
    catalog: &FoodCatalogIndex,
    dish: &Dish,
    listed: &[(&str, &FoodCatalogEntry)],
    suggestions: &mut Vec<Suggestion>,
) {
    if listed.is_empty() {
        return;
    }
    let mut added: Vec<&str> = Vec::new();
    for step in lines(&fields.steps) {
        for food in catalog.resolve_all_foods(step) {
            let id = food.food_id.as_str();
            // El caldo y la masa salen de la propia receta; «la carne» ya está en la lista con su nombre.
            let made_here = id == "agua" || id.starts_with("caldo") || id.starts_with("masa");
            let known = listed.iter().any(|(_, have)| {
                related(&have.food_id, id)
                    || (food.culinary_role == CulinaryRole::Protein
                        && have.culinary_role == CulinaryRole::Protein)
            });
            if made_here || known || added.iter().any(|seen| related(seen, id)) {
                continue;
            }
            added.push(id);
            suggestions.push(Suggestion {
                place: SuggestionPlace::Ingredients,
                before: String::new(),
                after: with_amount(&said_name(food, step), food, dish),
                why: Some("Sale en los pasos y no está en los ingredientes".to_string()),
            });
        }
    }
}

/// Aplica las sugerencias aceptadas. Las que ya no encajan con el texto se ignoran.
#[must_use]
pub fn apply_suggestions(fields: &WrittenRecipe, accepted: &[Suggestion]) -> WrittenRecipe {
    let mut out = fields.clone();
    for suggestion in accepted {
        let text = match suggestion.place {
            SuggestionPlace::Ingredients => &mut out.ingredients,
            SuggestionPlace::Steps => &mut out.steps,
        };
        let mut all: Vec<String> = text.lines().map(str::to_string).collect();
        if suggestion.before.is_empty() {
            all.push(suggestion.after.clone());
        } else if let Some(line) = all.iter_mut().find(|line| line.trim() == suggestion.before) {
            line.clone_from(&suggestion.after);
        }
        *text = all.join("\n");
    }
    out
}
