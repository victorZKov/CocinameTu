//! Cambia la cantidad dentro de la frase de un ingrediente: «1 diente de ajo» → «2 dientes de ajo».
//!
//! Redondea como se hace en una cocina: huevos enteros, medias cebollas, gramos de cinco en cinco.

/// Cómo estaba escrita la cantidad y cómo queda. Sirve para corregir también los pasos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AmountChange {
    from: Vec<String>,
    to: String,
}

/// Cosas que no se parten por la mitad.
const WHOLE: &[&str] = &[
    "huevo",
    "yema",
    "clara",
    "rama",
    "ramita",
    "hoja",
    "diente",
    "pizca",
    "puñado",
    "chorrito",
    "chorro",
    "pellizco",
    "gota",
    "sobre",
    "clavo",
    "grano",
    "guindilla",
    "cayena",
    "loncha",
    "lámina",
    "oblea",
    "gamba",
    "langostino",
    "almendra",
    "nuez",
    "aceituna",
];

/// Envases: el peso entre paréntesis es el de cada uno y no cambia.
const CONTAINERS: &[&str] = &[
    "lata", "bote", "paquete", "sobre", "brik", "tarro", "botella", "bolsa", "tarrina", "tableta",
    "caja",
];

const ADJECTIVES: &[&str] = &[
    "grande", "mediano", "mediana", "pequeño", "pequeña", "maduro", "madura", "entero", "entera",
    "rojo", "roja", "verde", "blanco", "blanca", "seco", "seca", "fresco", "fresca", "sopero",
    "sopera", "colmado", "colmada", "raso", "rasa", "duro", "dura", "cocido", "cocida", "tierno",
    "tierna", "gordo", "gorda", "dulce", "italiano", "italiana", "pelado", "pelada", "picado",
    "picada", "rallado", "rallada", "batido", "batida", "natural",
];

/// Palabras en singular que la regla general de quitar «es» estropearía.
const SINGULAR_IN_E: &[&str] = &["chile", "sobre", "molde", "aguacate"];

#[derive(Clone, Copy)]
enum Metric {
    Grams(f64),
    Millilitres(f64),
}

fn metric(unit: &str) -> Option<Metric> {
    Some(match unit.trim_end_matches('.').to_lowercase().as_str() {
        "g" | "gr" | "grs" | "gramo" | "gramos" => Metric::Grams(1.0),
        "kg" | "kgs" | "kilo" | "kilos" | "kilogramo" | "kilogramos" => Metric::Grams(1000.0),
        "ml" | "mililitro" | "mililitros" => Metric::Millilitres(1.0),
        "cl" | "centilitro" | "centilitros" => Metric::Millilitres(10.0),
        "dl" | "decilitro" | "decilitros" => Metric::Millilitres(100.0),
        "l" | "lt" | "litro" | "litros" => Metric::Millilitres(1000.0),
        _ => return None,
    })
}

fn decimal(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    format!("{rounded}").replace('.', ",")
}

fn round_metric(value: f64) -> f64 {
    let step = match value {
        v if v < 5.0 => 0.5,
        v if v < 30.0 => 1.0,
        v if v < 1000.0 => 5.0,
        _ => 50.0,
    };
    ((value / step).round() * step).max(step)
}

fn write_metric(kind: Metric, amount: f64) -> String {
    match kind {
        Metric::Grams(size) => match round_metric(amount * size) {
            g if g >= 1000.0 => format!("{} kg", decimal(g / 1000.0)),
            g => format!("{} g", decimal(g)),
        },
        Metric::Millilitres(size) => match round_metric(amount * size) {
            1000.0 => "1 litro".to_string(),
            ml if ml > 1000.0 => format!("{} litros", decimal(ml / 1000.0)),
            ml => format!("{} ml", decimal(ml)),
        },
    }
}

fn round_count(value: f64, whole: bool) -> f64 {
    if whole || value >= 4.0 {
        value.round().max(1.0)
    } else if value < 0.875 {
        ((value * 4.0).round() / 4.0).max(0.25)
    } else {
        (value * 2.0).round() / 2.0
    }
}

fn write_count(value: f64) -> String {
    let units = value.trunc();
    let part = match value - units {
        f if f < 0.1 => "",
        f if f < 0.4 => "¼",
        f if f < 0.6 => "½",
        _ => "¾",
    };
    match (units > 0.0, part.is_empty()) {
        (true, true) => format!("{units}"),
        (true, false) => format!("{units}{part}"),
        _ => part.to_string(),
    }
}

fn singular(word: &str) -> String {
    let lower = word.to_lowercase();
    let Some(stem) = lower.strip_suffix('s') else {
        return lower;
    };
    if SINGULAR_IN_E.contains(&stem) {
        return stem.to_string();
    }
    for (plural, single) in [
        ("ces", "z"),
        ("ones", "ón"),
        ("ines", "ín"),
        ("anes", "án"),
        ("enes", "én"),
    ] {
        if let Some(root) = lower.strip_suffix(plural) {
            // «panes» es «pan»: la tilde solo aparece en palabras de más de una sílaba.
            return if root.chars().count() < 2 {
                lower.trim_end_matches("es").to_string()
            } else {
                format!("{root}{single}")
            };
        }
    }
    match lower.strip_suffix("es") {
        Some(root) if root.ends_with(['l', 'r']) && !root.ends_with("br") => root.to_string(),
        _ => stem.to_string(),
    }
}

fn plural(single: &str) -> String {
    for (ending, plural) in [
        ("z", "ces"),
        ("ón", "ones"),
        ("ín", "ines"),
        ("án", "anes"),
        ("én", "enes"),
    ] {
        if let Some(root) = single.strip_suffix(ending) {
            return format!("{root}{plural}");
        }
    }
    match single.chars().last() {
        Some('a' | 'e' | 'i' | 'o' | 'u' | 'á' | 'é' | 'ó') => format!("{single}s"),
        Some('s' | 'x') | None => single.to_string(),
        Some(_) => format!("{single}es"),
    }
}

/// Pone la palabra en singular o plural y conserva la puntuación del final.
fn agree(word: &str, many: bool) -> String {
    let core = word.trim_end_matches(|c: char| !c.is_alphabetic());
    let tail = &word[core.len()..];
    // Siglas y tallas («XL», «M») y abreviaturas con punto se dejan como están.
    let abbreviation = tail.starts_with('.') && core.chars().count() <= 4;
    if core.is_empty() || abbreviation || core.chars().all(char::is_uppercase) {
        return word.to_string();
    }
    let single = singular(core);
    format!("{}{tail}", if many { plural(&single) } else { single })
}

fn fraction(word: &str) -> Option<f64> {
    match word {
        "½" => return Some(0.5),
        "¼" => return Some(0.25),
        "¾" => return Some(0.75),
        "⅓" => return Some(1.0 / 3.0),
        "⅔" => return Some(2.0 / 3.0),
        _ => {}
    }
    let (top, bottom) = word.split_once('/')?;
    let (top, bottom) = (top.parse::<f64>().ok()?, bottom.parse::<f64>().ok()?);
    (bottom > 0.0).then_some(top / bottom)
}

fn plain_number(word: &str) -> Option<f64> {
    if !word.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // «1.000 g» son mil gramos; «1.5 kg» es kilo y medio.
    if let Some((left, right)) = word.split_once('.') {
        if right.len() == 3 && right.chars().all(|c| c.is_ascii_digit()) {
            return format!("{left}{right}").parse().ok();
        }
    }
    word.replace([',', '\''], ".").parse().ok()
}

fn number_word(word: &str) -> Option<f64> {
    Some(match word.to_lowercase().as_str() {
        "medio" | "media" => 0.5,
        "un" | "una" | "uno" => 1.0,
        "dos" => 2.0,
        "tres" => 3.0,
        "cuatro" => 4.0,
        "cinco" => 5.0,
        "seis" => 6.0,
        "siete" => 7.0,
        "ocho" => 8.0,
        "nueve" => 9.0,
        "diez" => 10.0,
        "doce" => 12.0,
        _ => return None,
    })
}

struct Amount<'a> {
    low: f64,
    high: Option<f64>,
    /// Unidad pegada al número: «200g».
    glued: &'a str,
    /// Palabras que ocupa.
    words: usize,
}

fn single_amount(words: &[&str]) -> Option<(f64, usize)> {
    let first = *words.first()?;
    if let Some(value) = fraction(first) {
        return Some((value, 1));
    }
    let value = plain_number(first).or_else(|| number_word(first))?;
    match words.get(1).copied() {
        Some(next) if fraction(next).is_some() => {
            Some((value + fraction(next).unwrap_or_default(), 2))
        }
        Some("y") if matches!(words.get(2).copied(), Some("medio" | "media" | "1/2" | "½")) => {
            Some((value + 0.5, 3))
        }
        _ => Some((value, 1)),
    }
}

fn read_amount<'a>(words: &[&'a str]) -> Option<Amount<'a>> {
    let first = *words.first()?;
    if let Some((low, high)) = first.split_once(['-', '–']) {
        if let (Some(low), Some(high)) = (plain_number(low), plain_number(high)) {
            return Some(Amount {
                low,
                high: Some(high),
                glued: "",
                words: 1,
            });
        }
    }
    if let Some((low, used)) = single_amount(words) {
        if matches!(words.get(used).copied(), Some("o" | "a" | "-" | "–")) {
            if let Some((high, more)) = words.get(used + 1..).and_then(single_amount) {
                return Some(Amount {
                    low,
                    high: Some(high),
                    glued: "",
                    words: used + 1 + more,
                });
            }
        }
        return Some(Amount {
            low,
            high: None,
            glued: "",
            words: used,
        });
    }
    // «200g», «1½»
    let split = first.find(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.' | '/')))?;
    let (number, rest) = first.split_at(split);
    let value = fraction(number).or_else(|| plain_number(number))?;
    if let Some(extra) = fraction(rest) {
        return Some(Amount {
            low: value + extra,
            high: None,
            glued: "",
            words: 1,
        });
    }
    rest.chars().all(char::is_alphabetic).then_some(Amount {
        low: value,
        high: None,
        glued: rest,
        words: 1,
    })
}

/// Posición de la cantidad: al principio, detrás de dos puntos, o un número con unidad de medida.
fn find_amount<'a>(words: &[&'a str]) -> Option<(usize, Amount<'a>)> {
    for (at, word) in words.iter().enumerate() {
        if word.starts_with('(') {
            return None;
        }
        let Some(amount) = words.get(at..).and_then(read_amount) else {
            continue;
        };
        let introduced = at == 0
            || words
                .get(at - 1)
                .is_some_and(|before| before.ends_with(':') || matches!(*before, "-" | "–" | "•"));
        let measured = metric(amount.glued).is_some()
            || words
                .get(at + amount.words)
                .is_some_and(|unit| metric(unit).is_some());
        if introduced || measured {
            return Some((at, amount));
        }
    }
    None
}

/// Multiplica la cantidad escrita en `text`. Sin cantidad («sal al gusto»), devuelve la misma frase.
pub(crate) fn rescale_text(text: &str, factor: f64) -> (String, Option<AmountChange>) {
    let unchanged = || (text.to_string(), None);
    if (factor - 1.0).abs() < 1e-9 {
        return unchanged();
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some((at, amount)) = find_amount(&words) else {
        return unchanged();
    };
    let after = at + amount.words;
    let next = words.get(after).copied().unwrap_or_default();
    if singular(next) == "poco" {
        return unchanged();
    }

    let glued = !amount.glued.is_empty();
    let noun = if glued { amount.glued } else { next };
    let mut rest_from = if glued { after } else { after + 1 };
    let mut container = false;
    let changed = if let Some(kind) = metric(noun) {
        match amount.high {
            Some(high) => format!(
                "{} a {}",
                write_metric(kind, amount.low * factor),
                write_metric(kind, high * factor)
            ),
            None => write_metric(kind, amount.low * factor),
        }
    } else {
        let name = singular(noun.trim_end_matches(|c: char| !c.is_alphabetic()));
        container = CONTAINERS.contains(&name.as_str());
        let whole = WHOLE.contains(&name.as_str()) || container;
        let low = round_count(amount.low * factor, whole);
        let high = amount.high.map(|high| round_count(high * factor, whole));
        let number = match high {
            Some(high) if (high - low).abs() > 0.01 => {
                format!("{} o {}", write_count(low), write_count(high))
            }
            _ => write_count(low),
        };
        let many = high.unwrap_or(low) > 1.0;
        let mut out = number;
        // «2 de ajo», «3 (medianos)»: no hay nombre que concordar.
        if noun.is_empty() || noun.starts_with('(') || noun == "de" {
            rest_from = after;
        } else {
            out = format!("{out} {}", agree(noun, many));
            while let Some(word) = words.get(rest_from) {
                let bare = word.trim_end_matches(|c: char| !c.is_alphabetic());
                if !ADJECTIVES.contains(&singular(bare).as_str()) {
                    break;
                }
                out = format!("{out} {}", agree(word, many));
                rest_from += 1;
            }
        }
        out
    };

    let mut rest = words.get(rest_from..).unwrap_or_default().join(" ");
    // «3 patatas (600 g)»: el peso del paréntesis es el total y también cambia.
    if !container {
        if let (Some(open), Some(close)) = (rest.find('('), rest.find(')')) {
            if open < close {
                let (inside, _) = rescale_text(&rest[open + 1..close], factor);
                rest = format!("{}({inside}{}", &rest[..open], &rest[close..]);
            }
        }
    }
    let mut out = words.get(..at).unwrap_or_default().join(" ");
    for piece in [&changed, &rest] {
        if !out.is_empty() && !piece.is_empty() {
            out.push(' ');
        }
        out.push_str(piece);
    }
    let from = words
        .get(at..rest_from)
        .unwrap_or_default()
        .iter()
        .map(|word| word.to_lowercase())
        .collect::<Vec<_>>();
    // Un número suelto no basta para reconocer la cantidad en un paso.
    let change = (from.len() > 1 || glued).then_some(AmountChange { from, to: changed });
    (out, change)
}

/// Cambia en un paso las cantidades que repiten las de los ingredientes («añadir los 200 g de pan»).
pub(crate) fn rescale_step(text: &str, changes: &[AmountChange]) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut at = 0;
    while at < words.len() {
        let hit = changes.iter().find_map(|change| {
            let slice = words.get(at..at + change.from.len())?;
            let last = slice.last()?;
            let tail = &last[last.trim_end_matches([',', '.', ';', ':', ')']).len()..];
            let same = slice
                .iter()
                .zip(&change.from)
                .enumerate()
                .all(|(i, (a, b))| {
                    let word = if i + 1 == slice.len() {
                        a.trim_end_matches([',', '.', ';', ':', ')'])
                    } else {
                        a
                    };
                    word.to_lowercase() == b.trim_end_matches([',', ';'])
                });
            same.then(|| {
                (
                    change.from.len(),
                    format!("{}{tail}", change.to.trim_end_matches([',', ';'])),
                )
            })
        });
        if let Some((used, new)) = hit {
            out.push(new);
            at += used;
        } else {
            out.push(words[at].to_string());
            at += 1;
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_change_inside_the_sentence() {
        for (text, factor, expected) in [
            ("1 kg de tomate", 2.0, "2 kg de tomate"),
            ("1 kg de tomate", 0.5, "500 g de tomate"),
            ("200 g de pan", 1.5, "300 g de pan"),
            ("600 g de patatas", 2.0, "1,2 kg de patatas"),
            ("200g de harina", 0.5, "100 g de harina"),
            ("1.000 g de carne", 0.5, "500 g de carne"),
            ("1 litro de leche entera", 1.5, "1,5 litros de leche entera"),
            ("500 ml de caldo", 2.0, "1 litro de caldo"),
            ("1 diente de ajo", 2.0, "2 dientes de ajo"),
            ("1 diente de ajo", 0.5, "1 diente de ajo"),
            ("4 huevos", 0.25, "1 huevo"),
            ("3 huevos M", 2.0, "6 huevos M"),
            ("3 huevos", 1.5, "5 huevos"),
            ("1 cebolla grande", 2.0, "2 cebollas grandes"),
            (
                "2 cebollas grandes, picadas",
                0.5,
                "1 cebolla grande, picada",
            ),
            ("1 cebolla", 0.5, "½ cebolla"),
            ("medio limón", 2.0, "1 limón"),
            ("Un limón", 3.0, "3 limones"),
            ("1/2 vaso de leche", 3.0, "1½ vasos de leche"),
            ("1 1/2 cucharadas de azúcar", 2.0, "3 cucharadas de azúcar"),
            ("½ calabacín", 4.0, "2 calabacines"),
            ("1½ vasos de leche", 2.0, "3 vasos de leche"),
            ("2-3 zanahorias", 2.0, "4 o 6 zanahorias"),
            ("2 o 3 zanahorias", 2.0, "4 o 6 zanahorias"),
            ("Harina: 250 g", 2.0, "Harina: 500 g"),
            ("Azúcar 100 g", 2.0, "Azúcar 200 g"),
            ("3 patatas (600 g)", 2.0, "6 patatas (1,2 kg)"),
            ("1 lata de tomate (400 g)", 2.0, "2 latas de tomate (400 g)"),
            ("1 sobre de levadura", 2.0, "2 sobres de levadura"),
            ("2 cdas. de aceite", 2.0, "4 cdas. de aceite"),
            ("Sal al gusto", 2.0, "Sal al gusto"),
            ("un poco de sal", 2.0, "un poco de sal"),
            ("Harina tipo 00", 2.0, "Harina tipo 00"),
            ("1 kg de tomate", 1.0, "1 kg de tomate"),
        ] {
            assert_eq!(rescale_text(text, factor).0, expected, "{text} × {factor}");
        }
    }

    #[test]
    fn steps_follow_the_ingredients_but_times_do_not() {
        let changes: Vec<_> = ["200 g de pan", "2 huevos"]
            .iter()
            .filter_map(|text| rescale_text(text, 2.0).1)
            .collect();
        assert_eq!(
            rescale_step(
                "Mezclar los 200 g de pan con 2 huevos, y cocer 2 minutos a 200 grados.",
                &changes
            ),
            "Mezclar los 400 g de pan con 4 huevos, y cocer 2 minutos a 200 grados."
        );
    }
}
