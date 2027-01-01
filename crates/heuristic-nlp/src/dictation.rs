//! Ordena lo que se dicta en voz alta (`SPEC.md` §6.6, punto 3).
//!
//! El reconocedor de voz entrega texto corrido, a menudo sin puntuación. Aquí se convierte en los
//! mismos campos que rellena quien escribe la receta ([`WrittenRecipe`]): un ingrediente o un paso
//! por línea. El análisis de cada línea lo hace después el parser de siempre. No se inventan datos:
//! lo que no se dijo queda sin poner y [`review_marks`] lo señala.

use recetario_domain::{
    normalize_search_text, CulinaryRole, DictationReviewField, DictationReviewMark,
    DictationSection, MAX_SERVINGS,
};
use recetario_nutrition::{FoodCatalogIndex, MeasureUnit};
use serde::{Deserialize, Serialize};

use crate::WrittenRecipe;

/// Texto de un campo, ya ordenado.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TidyDictation {
    pub text: String,
    /// Personas, si se dijo para cuántas es.
    pub servings: Option<u8>,
}

/// Receta contada de corrido, repartida en campos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArrangedDictation {
    pub fields: WrittenRecipe,
    /// Personas, si se dijo para cuántas es. Si no, `fields.servings` lleva el valor habitual.
    pub servings: Option<u8>,
}

const DEFAULT_SERVINGS: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pause {
    None,
    Comma,
    Stop,
}

#[derive(Debug, Clone)]
struct Word {
    text: String,
    norm: String,
    /// Puntuación que sigue a la palabra.
    pause: Pause,
}

impl Word {
    fn new(text: &str, pause: Pause) -> Self {
        Self {
            text: text.to_string(),
            norm: normalize_search_text(text),
            pause,
        }
    }

    fn is_number(&self) -> bool {
        self.text.starts_with(|c: char| c.is_ascii_digit())
    }
}

fn words_of(text: &str) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    for line in text.lines() {
        for raw in line.split_whitespace() {
            let token = raw.trim_start_matches(['¿', '¡', '"', '«', '(', '-', '—', '…']);
            let body = token
                .trim_end_matches([',', '.', ';', ':', '!', '?', '"', '»', ')', '…', '-', '—']);
            let tail = &token[body.len()..];
            let pause = if tail.contains(['.', ';', '!', '?', '…']) {
                Pause::Stop
            } else if tail.contains([',', ':']) {
                Pause::Comma
            } else {
                Pause::None
            };
            if body.is_empty() {
                raise_pause(&mut out, pause);
            } else {
                out.push(Word::new(body, pause));
            }
        }
        raise_pause(&mut out, Pause::Stop);
    }
    out
}

fn raise_pause(words: &mut [Word], pause: Pause) {
    if let Some(last) = words.last_mut() {
        if pause == Pause::Stop || last.pause == Pause::None {
            last.pause = pause;
        }
    }
}

fn is_one_of(word: Option<&Word>, options: &[&str]) -> bool {
    word.is_some_and(|w| options.contains(&w.norm.as_str()))
}

/// `true` si en `at` empiezan las palabras de `phrase`, dichas sin pausa entre ellas.
fn phrase_at(words: &[Word], at: usize, phrase: &str) -> Option<usize> {
    let mut used = 0;
    for part in phrase.split(' ') {
        let word = words.get(at + used)?;
        if word.norm != part || (used > 0 && words[at + used - 1].pause == Pause::Stop) {
            return None;
        }
        used += 1;
    }
    Some(used)
}

fn any_phrase_at(words: &[Word], at: usize, phrases: &[&str]) -> Option<usize> {
    phrases.iter().find_map(|p| phrase_at(words, at, p))
}

// --- Muletillas ---

const FILLERS: &[&str] = &[
    "a ver",
    "o sea",
    "es decir",
    "como te digo",
    "ya te digo",
    "eh",
    "ehm",
    "em",
    "mmm",
    "mm",
    "hmm",
    "ah",
    "ay",
    "pues",
    "digamos",
    "hija",
    "hijo",
];
/// Solo son muletilla al empezar a hablar, tras una pausa o antes de otro enlace: «aceite bueno» no lo es.
const FILLERS_AT_START: &[&str] = &["bueno", "vale", "mira", "venga", "oye", "nada"];

fn drop_fillers(words: Vec<Word>) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::with_capacity(words.len());
    let mut i = 0;
    let mut after_filler = true;
    while i < words.len() {
        let free = after_filler || out.last().is_none_or(|w| w.pause != Pause::None);
        let used = any_phrase_at(&words, i, FILLERS).or_else(|| {
            let linked = is_one_of(
                words.get(i + 1),
                &[
                    "y", "pues", "luego", "despues", "eh", "mejor", "no", "perdon",
                ],
            );
            any_phrase_at(&words, i, FILLERS_AT_START)
                .filter(|n| (free || linked) && phrase_at(&words, i + n, "mas").is_none())
        });
        if let Some(used) = used {
            raise_pause_if_any(&mut out, words[i + used - 1].pause);
            after_filler = true;
            i += used;
        } else {
            out.push(words[i].clone());
            after_filler = false;
            i += 1;
        }
    }
    out
}

fn raise_pause_if_any(words: &mut [Word], pause: Pause) {
    if pause != Pause::None {
        raise_pause(words, pause);
    }
}

// --- Números hablados ---

fn small_number(norm: &str) -> Option<u32> {
    Some(match norm {
        "uno" => 1,
        "dos" => 2,
        "tres" => 3,
        "cuatro" => 4,
        "cinco" => 5,
        "seis" => 6,
        "siete" => 7,
        "ocho" => 8,
        "nueve" => 9,
        "diez" => 10,
        "once" => 11,
        "doce" => 12,
        "trece" => 13,
        "catorce" => 14,
        "quince" => 15,
        "dieciseis" => 16,
        "diecisiete" => 17,
        "dieciocho" => 18,
        "diecinueve" => 19,
        "veinte" => 20,
        "veintiuno" | "veintiun" | "veintiuna" => 21,
        "veintidos" => 22,
        "veintitres" => 23,
        "veinticuatro" => 24,
        "veinticinco" => 25,
        "veintiseis" => 26,
        "veintisiete" => 27,
        "veintiocho" => 28,
        "veintinueve" => 29,
        "treinta" => 30,
        "cuarenta" => 40,
        "cincuenta" => 50,
        "sesenta" => 60,
        "setenta" => 70,
        "ochenta" => 80,
        "noventa" => 90,
        _ => return None,
    })
}

fn hundreds(norm: &str) -> Option<u32> {
    Some(match norm {
        "cien" | "ciento" => 100,
        "doscientos" | "doscientas" => 200,
        "trescientos" | "trescientas" => 300,
        "cuatrocientos" | "cuatrocientas" => 400,
        "quinientos" | "quinientas" => 500,
        "seiscientos" | "seiscientas" => 600,
        "setecientos" | "setecientas" => 700,
        "ochocientos" | "ochocientas" => 800,
        "novecientos" | "novecientas" => 900,
        _ => return None,
    })
}

/// Número menor que mil dicho con palabras a partir de `at`: valor y palabras que ocupa.
fn below_thousand(words: &[Word], at: usize) -> Option<(u32, usize)> {
    let norm = |i: usize| -> &str {
        let joined = i == at || words.get(i - 1).is_some_and(|w| w.pause == Pause::None);
        words
            .get(i)
            .filter(|_| joined)
            .map_or("", |w| w.norm.as_str())
    };
    let mut value = 0;
    let mut used = 0;
    if let Some(h) = hundreds(norm(at)) {
        value = h;
        used = 1;
    }
    if let Some(n) = small_number(norm(at + used)) {
        value += n;
        used += 1;
        if (30..=90).contains(&n) && norm(at + used) == "y" {
            let unit = match norm(at + used + 1) {
                "un" | "una" => Some(1),
                other => small_number(other).filter(|u| *u < 10),
            };
            if let Some(u) = unit {
                value += u;
                used += 2;
            }
        }
    }
    (used > 0).then_some((value, used))
}

fn spoken_number(words: &[Word], at: usize) -> Option<(u32, usize)> {
    let (head, mut used) = match below_thousand(words, at) {
        Some(found) => found,
        None if words.get(at)?.norm == "mil" => (1, 0),
        None => return None,
    };
    if words.get(at + used).is_some_and(|w| w.norm == "mil")
        && (used == 0 || words[at + used - 1].pause == Pause::None)
    {
        used += 1;
        let mut value = head * 1000;
        if words[at + used - 1].pause == Pause::None {
            if let Some((rest, n)) = below_thousand(words, at + used) {
                value += rest;
                used += n;
            }
        }
        return Some((value, used));
    }
    Some((head, used))
}

/// Medidas de kilo y litro con cuartos: «cuarto y mitad», «tres cuartos de kilo», «un cuarto de litro».
fn quarter_measure(words: &[Word], at: usize) -> Option<(&'static str, usize)> {
    const MEASURES: &[(&str, &str)] = &[
        ("un cuarto y mitad", "375 g"),
        ("cuarto y mitad", "375 g"),
        ("tres cuartos de kilo", "750 g"),
        ("un cuarto de kilo", "250 g"),
        ("cuarto de kilo", "250 g"),
        ("un cuarto kilo", "250 g"),
        ("cuarto kilo", "250 g"),
        ("tres cuartos de litro", "750 ml"),
        ("un cuarto de litro", "250 ml"),
        ("cuarto de litro", "250 ml"),
        ("docena y media", "18"),
        ("una docena y media", "18"),
    ];
    MEASURES
        .iter()
        .find_map(|(said, value)| phrase_at(words, at, said).map(|used| (*value, used)))
}

/// Palabras que, tras «un» o «una», no cuentan unidades: «un poco de sal».
const VAGUE_AMOUNTS: &[&str] = &[
    "poco", "poquito", "poquitin", "pelin", "pizca", "pellizco", "chorrito", "chorro", "chorreon",
    "punado", "punadito", "par", "buen", "buena", "pizquita", "hilo",
];

const COUNTED_IN_STEPS: &[&str] = &[
    "minuto",
    "minutos",
    "minutitos",
    "hora",
    "horas",
    "segundo",
    "segundos",
    "grado",
    "grados",
    "dia",
    "dias",
    "noches",
    "gramo",
    "gramos",
    "kilo",
    "kilos",
    "litro",
    "litros",
    "mililitros",
    "cucharada",
    "cucharadas",
    "cucharadita",
    "cucharaditas",
    "vaso",
    "vasos",
    "taza",
    "tazas",
    "centimetros",
    "veces",
    "partes",
];

fn write_numbers(words: Vec<Word>, in_steps: bool) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        if let Some((value, used)) = quarter_measure(&words, i) {
            let pause = words[i + used - 1].pause;
            out.extend(value.split(' ').map(|part| Word::new(part, Pause::None)));
            raise_pause_if_any(&mut out, pause);
            i += used;
            continue;
        }
        if let Some((value, used)) = spoken_number(&words, i) {
            let next = words.get(i + used);
            let fraction = is_one_of(next, &["cuartos", "tercios"]);
            let counted = value >= 20 || is_one_of(next, COUNTED_IN_STEPS);
            let or_more = is_one_of(next, &["o"])
                && spoken_number(&words, i + used + 1)
                    .is_some_and(|(_, n)| is_one_of(words.get(i + used + 1 + n), COUNTED_IN_STEPS));
            if !fraction && (!in_steps || counted || or_more) {
                // «uno» suelto en los pasos es un pronombre, no una cantidad.
                out.push(Word::new(&value.to_string(), words[i + used - 1].pause));
            } else {
                out.extend(words[i..i + used].iter().cloned());
            }
            i += used;
            continue;
        }
        let word = &words[i];
        let next = words.get(i + 1);
        if !in_steps && matches!(word.norm.as_str(), "un" | "una") {
            if is_one_of(next, VAGUE_AMOUNTS) || is_one_of(next, &["cuarto", "tercio", "docena"]) {
                out.push(word.clone());
            } else {
                out.push(Word::new("1", word.pause));
            }
            i += 1;
            continue;
        }
        // «kilo y medio» sin número delante es un kilo y medio.
        if matches!(word.norm.as_str(), "kilo" | "litro")
            && phrase_at(&words, i + 1, "y medio").is_some()
            && !out.last().is_some_and(Word::is_number)
        {
            out.push(Word::new("1", Pause::None));
        }
        out.push(word.clone());
        i += 1;
    }
    if in_steps {
        out
    } else {
        join_ranges(out)
    }
}

/// «2 o 3 dientes» pasa a «2-3 dientes», que es como lo entiende el parser.
fn join_ranges(words: Vec<Word>) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let is_range = words[i].is_number()
            && is_one_of(words.get(i + 1), &["o"])
            && words.get(i + 2).is_some_and(Word::is_number);
        if is_range {
            let joined = format!("{}-{}", words[i].text, words[i + 2].text);
            out.push(Word::new(&joined, words[i + 2].pause));
            i += 3;
        } else {
            out.push(words[i].clone());
            i += 1;
        }
    }
    out
}

// --- Personas ---

const PEOPLE: &[&str] = &[
    "personas",
    "persona",
    "comensales",
    "comensal",
    "raciones",
    "racion",
    "platos",
];

/// Quita «para cuatro personas» y devuelve el número.
fn take_servings(words: &mut Vec<Word>) -> Option<u8> {
    for i in 0..words.len() {
        let Some(value) = words[i]
            .text
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=MAX_SERVINGS).contains(n))
        else {
            continue;
        };
        let before = i.checked_sub(1).and_then(|p| words.get(p));
        let said_for = is_one_of(before, &["para", "somos", "unas", "unos"]);
        let people = is_one_of(words.get(i + 1), PEOPLE) && words[i].pause == Pause::None;
        // «para 4» a secas vale si detrás no viene de qué son («para 2 moldes»).
        let alone = is_one_of(before, &["para", "somos"])
            && (words[i].pause != Pause::None
                || words.get(i + 1).is_none_or(|next| {
                    next.is_number()
                        || matches!(
                            next.norm.as_str(),
                            "y" | "lleva"
                                | "medio"
                                | "media"
                                | "un"
                                | "una"
                                | "necesitas"
                                | "se"
                                | "los"
                                | "hacen"
                                | "hace"
                                | "primero"
                        )
                }));
        if !people && !alone {
            continue;
        }
        let end = i + usize::from(people);
        let mut start = i - usize::from(said_for);
        while start > 0
            && matches!(
                words[start - 1].norm.as_str(),
                "es" | "son" | "para" | "esto"
            )
        {
            start -= 1;
        }
        let pause = words[end].pause;
        words.drain(start..=end);
        raise_pause_if_any(&mut words[..start], pause);
        return Some(value);
    }
    None
}

// --- Rectificaciones ---

const CORRECTIONS: &[&str] = &[
    "no no perdon",
    "no perdon",
    "no espera",
    "no mejor",
    "no digo",
    "ay no",
    "no no",
    "perdon no",
    "perdona",
    "perdon",
    "mejor dicho",
    "quiero decir",
    "me he equivocado",
    "digo",
];

/// Cantidad al principio de `words`: cuántas palabras ocupan el número y su medida.
fn amount_len(words: &[Word]) -> (usize, usize) {
    let quantity = match words.first() {
        Some(w) if w.is_number() => 1,
        Some(w)
            if matches!(
                w.norm.as_str(),
                "medio" | "media" | "un" | "una" | "unos" | "unas"
            ) =>
        {
            1
        }
        _ => return (0, 0),
    };
    let mut unit = 0;
    if words[quantity - 1].pause == Pause::None
        && words.get(quantity).is_some_and(|w| {
            MeasureUnit::parse_spanish(&w.text).is_some()
                || COUNTED_IN_STEPS.contains(&w.norm.as_str())
                || VAGUE_AMOUNTS.contains(&w.norm.as_str())
        })
    {
        unit = 1;
        if phrase_at(words, quantity + 1, "y medio").is_some()
            || phrase_at(words, quantity + 1, "y media").is_some()
        {
            unit = 3;
        }
    }
    (quantity, unit)
}

/// Aplica «dos huevos, no, tres» y «perdón, trescientos» sobre la lista de ingredientes.
fn apply_ingredient_corrections(mut words: Vec<Word>) -> Vec<Word> {
    let mut i = 0;
    while i < words.len() {
        let said = any_phrase_at(&words, i, CORRECTIONS).or_else(|| {
            // Un «no» suelto solo corrige si detrás viene otra cantidad.
            (matches!(words[i].norm.as_str(), "no" | "mejor") && amount_len(&words[i + 1..]).0 > 0)
                .then_some(1)
        });
        let Some(used) = said else {
            i += 1;
            continue;
        };
        let mut from = i + used;
        while is_one_of(words.get(from), &["son", "eran", "es", "que", "no"]) {
            from += 1;
        }
        if i == 0 || from >= words.len() {
            words.drain(i..from);
            continue;
        }

        let mut start = i - 1;
        while start > 0 {
            if starts_amount(&words, start) || words[start - 1].pause != Pause::None {
                break;
            }
            if is_one_of(words.get(start - 1), &["y", "con"]) {
                break;
            }
            start -= 1;
        }
        let mut end = from + 1;
        while end < words.len()
            && words[end - 1].pause == Pause::None
            && !starts_amount(&words, end)
            && words[end].norm != "y"
            && any_phrase_at(&words, end, CORRECTIONS).is_none()
        {
            end += 1;
        }
        let (new_q, new_u) = amount_len(&words[from..end]);
        // «3 kilos y medio»: la «y» de la fracción no corta.
        let end = end.max(from + new_q + new_u);
        let (old_q, old_u) = amount_len(&words[start..i]);

        let old = words[start..i].to_vec();
        let new = words[from..end].to_vec();
        let new_name = &new[new_q + new_u..];
        let old_name = &old[old_q + old_u..];
        let (amount, unit) = if new_q > 0 {
            let unit = if new_u > 0 || (!new_name.is_empty() && new_name[0].norm != "de") {
                &new[new_q..new_q + new_u]
            } else {
                &old[old_q..old_q + old_u]
            };
            (&new[..new_q], unit)
        } else {
            (&old[..old_q], &old[old_q..old_q + old_u])
        };
        let name = if new_name.is_empty() {
            old_name
        } else {
            new_name
        };
        let mut fixed: Vec<Word> = amount.iter().chain(unit).cloned().collect();
        if !unit.is_empty() && name.first().is_some_and(|w| w.norm != "de") {
            fixed.push(Word::new("de", Pause::None));
        }
        fixed.extend(name.iter().cloned());
        for word in &mut fixed {
            word.pause = Pause::None;
        }
        raise_pause(&mut fixed, new.last().map_or(Pause::None, |w| w.pause));
        let next = start + fixed.len();
        words.splice(start..end, fixed);
        i = next.max(1);
    }
    words
}

/// Aplica «diez minutos, no, quince» en los pasos. Sin una cantidad que cambiar solo quita el aviso.
fn apply_step_corrections(mut words: Vec<Word>) -> Vec<Word> {
    let mut i = 0;
    while i < words.len() {
        let explicit = any_phrase_at(&words, i, CORRECTIONS);
        if explicit.is_none() && words[i].norm != "no" {
            i += 1;
            continue;
        }
        let used = explicit.unwrap_or(1);
        let mut from = i + used;
        while is_one_of(
            words.get(from),
            &["a", "durante", "unos", "unas", "son", "que"],
        ) {
            from += 1;
        }
        let (new_q, new_u) = amount_len(&words[from.min(words.len())..]);
        let is_amount = new_q > 0 && words[from].is_number();
        let found = (i.saturating_sub(8)..i).rev().find(|&at| {
            let (q, u) = amount_len(&words[at..i]);
            q > 0
                && words[at].is_number()
                && u > 0
                // Sin decir «perdón», las dos cantidades tienen que ir seguidas.
                && (explicit.is_some() || at + q + u == i)
        });
        match (is_amount, found) {
            (true, Some(at)) => {
                let (q, u) = amount_len(&words[at..i]);
                let mut fixed = words[from..from + new_q + new_u].to_vec();
                if new_u == 0 {
                    fixed.extend(words[at + q..at + q + u].iter().cloned());
                }
                let pause = words[from + new_q + new_u - 1].pause;
                for word in &mut fixed {
                    word.pause = Pause::None;
                }
                raise_pause(&mut fixed, pause);
                let next = at + fixed.len();
                words.splice(at..from + new_q + new_u, fixed);
                i = next;
            }
            _ if explicit.is_some() => {
                words.drain(i..i + used);
            }
            _ => i += 1,
        }
    }
    words
}

// --- Ingredientes ---

/// Si en `at` empieza la cantidad de otro ingrediente.
fn starts_amount(words: &[Word], at: usize) -> bool {
    let Some(word) = words.get(at) else {
        return false;
    };
    let opens = word.is_number()
        || matches!(
            word.norm.as_str(),
            "un" | "una" | "unos" | "unas" | "medio" | "media"
        );
    if !opens {
        return false;
    }
    let Some(before) = at.checked_sub(1).map(|p| &words[p]) else {
        return true;
    };
    if before.pause != Pause::None {
        return true;
    }
    // «2 vasos y medio» y «lata de 200 g» son una sola cantidad.
    let half = matches!(word.norm.as_str(), "medio" | "media");
    if half && before.norm == "y" {
        return !at.checked_sub(2).is_some_and(|p| {
            words[p].is_number() || MeasureUnit::parse_spanish(&words[p].text).is_some()
        });
    }
    !matches!(
        before.norm.as_str(),
        "de" | "del" | "para" | "en" | "a" | "o" | "por"
    ) && !before.is_number()
}

const INGREDIENT_LEADS: &[&str] = &[
    "los ingredientes son",
    "los ingredientes",
    "ingredientes",
    "lo que lleva es",
    "lleva",
    "llevan",
    "le pongo",
    "le pones",
    "le ponemos",
    "se le pone",
    "se le echa",
    "le echo",
    "le echas",
    "necesitas",
    "necesitamos",
    "necesito",
    "se necesitan",
    "se necesita",
    "hacen falta",
    "hace falta",
    "vas a necesitar",
    "hay que poner",
    "ponemos",
    "pones",
    "tambien",
    "luego",
    "despues",
    "ademas",
    "aparte",
    "y",
    "e",
    "con",
    "mas",
    "son",
    "es",
    "ya",
    "el",
    "la",
    "los",
    "las",
];
/// Cortan un ingrediente aunque no haya pausa ni cantidad.
const INGREDIENT_BREAKS: &[&str] = &[
    "tambien",
    "luego",
    "despues",
    "ademas",
    "lleva",
    "le pongo",
    "le pones",
    "le echo",
    "ya esta",
    "nada mas",
    "eso es todo",
];
const ENDINGS: &[&str] = &[
    "y ya esta",
    "ya esta",
    "y nada mas",
    "nada mas",
    "y eso es todo",
    "eso es todo",
    "y listo",
    "y ya",
    "y",
    "e",
    "con",
    "mas",
    "o",
    "ya",
];
const DESCRIPTIONS: &[&str] = &[
    "verde", "verdes", "rojo", "rojos", "roja", "rojas", "blanco", "blanca", "blancos", "blancas",
    "negro", "negra", "negros", "negras", "amarillo", "amarilla", "grande", "grandes", "pequeno",
    "pequena", "pequenos", "pequenas", "mediano", "mediana", "maduro", "maduros", "fresco",
    "fresca", "limpio", "limpia", "limpios", "limpias", "duro", "dura", "tierno", "tierna", "bien",
    "muy", "al", "a", "en", "sin", "para", "opcional", "que", "si", "de", "del",
];

fn is_description(word: Option<&Word>) -> bool {
    word.is_some_and(|w| {
        DESCRIPTIONS.contains(&w.norm.as_str())
            || (w.norm.len() > 5
                && ["ado", "ada", "ados", "adas", "ido", "ida", "idos", "idas"]
                    .iter()
                    .any(|end| w.norm.ends_with(end))
                && !matches!(
                    w.norm.as_str(),
                    "pescado"
                        | "bacalado"
                        | "helado"
                        | "ensalada"
                        | "mermelada"
                        | "empanada"
                        | "rebanada"
                        | "cucharada"
                        | "limonada"
                ))
    })
}

/// Dos alimentos seguidos sin nada en medio: «aceite de oliva sal pimienta».
fn starts_other_food(words: &[Word], start: usize, at: usize, catalog: &FoodCatalogIndex) -> bool {
    if at <= start
        || words[at].norm.len() < 3
        || matches!(
            words[at].norm.as_str(),
            "pera" | "oliva" | "virgen" | "crema"
        )
        || is_one_of(
            words.get(at - 1),
            &[
                "de", "del", "con", "para", "sin", "en", "al", "a", "la", "el", "tipo",
            ],
        )
        || MeasureUnit::parse_spanish(&words[at].text).is_some()
        || MeasureUnit::parse_spanish(&words[at - 1].text).is_some()
    {
        return false;
    }
    let id = |text: &str| catalog.resolve_food(text).map(|f| f.food_id.as_str());
    let (Some(before), Some(next)) = (id(&join(&words[start..at])), id(&words[at].text)) else {
        return false;
    };
    let both = id(&join(&words[start..=at]));
    before != next && (both == Some(before) || both == Some(next))
}

fn join(words: &[Word]) -> String {
    let mut out = String::new();
    for (i, word) in words.iter().enumerate() {
        out.push_str(&word.text);
        if i + 1 < words.len() {
            out.push_str(if word.pause == Pause::None { " " } else { ", " });
        }
    }
    out
}

fn strip<'a>(mut words: &'a [Word], leads: &[&str], endings: &[&str]) -> &'a [Word] {
    // Primero el final: en «ya está», quitar antes el «ya» dejaría «está».
    while let Some(at) = endings.iter().find_map(|phrase| {
        let at = words.len().checked_sub(phrase.split(' ').count())?;
        phrase_at(words, at, phrase).map(|_| at)
    }) {
        words = &words[..at];
    }
    while let Some(used) = any_phrase_at(words, 0, leads) {
        words = &words[used..];
    }
    words
}

fn sentence(words: &[Word]) -> String {
    let text = join(words);
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn ingredient_lines(words: &[Word], catalog: &FoodCatalogIndex) -> Vec<String> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut push = |from: usize, to: usize| {
        let item = strip(&words[from..to], INGREDIENT_LEADS, ENDINGS);
        if !item.is_empty() {
            lines.push(sentence(item));
        }
    };
    for at in 1..words.len() {
        let before = &words[at - 1];
        let for_part = is_one_of(words.get(at), &["para"])
            && is_one_of(words.get(at + 1), &["el", "la", "los", "las"]);
        let after_and = before.norm == "y" && (for_part || !is_description(words.get(at)));
        let fraction = matches!(words[at].norm.as_str(), "medio" | "media" | "cuarto");
        let cut = before.pause == Pause::Stop
            || (before.pause == Pause::Comma && !is_description(words.get(at)))
            || starts_amount(words, at)
            || (after_and && !fraction)
            || any_phrase_at(words, at, INGREDIENT_BREAKS).is_some()
            || starts_other_food(words, start, at, catalog);
        if cut {
            push(start, at);
            start = at;
        }
    }
    if start < words.len() {
        push(start, words.len());
    }
    lines
}

// --- Pasos ---

const VERBS: &[&str] = &[
    "pelar",
    "cortar",
    "picar",
    "trocear",
    "lavar",
    "limpiar",
    "rehogar",
    "pochar",
    "dorar",
    "cocinar",
    "hornear",
    "precalentar",
    "agregar",
    "mezclar",
    "montar",
    "amasar",
    "triturar",
    "colocar",
    "echar",
    "dejar",
    "reposar",
    "sazonar",
    "salar",
    "salpimentar",
    "tapar",
    "retirar",
    "reservar",
    "asar",
    "gratinar",
    "enfriar",
    "rebozar",
    "empanar",
    "machacar",
    "rallar",
    "colar",
    "apagar",
    "bajar",
    "sacar",
    "meter",
    "batir",
    "anadir",
    "hervir",
    "escurrir",
    "cubrir",
    "incorporar",
    "ligar",
    "espolvorear",
    "decorar",
    "emplatar",
    "untar",
    "forrar",
    "cuajar",
];
const IRREGULAR_VERBS: &[&str] = &[
    "cuece",
    "cuecen",
    "cueces",
    "cocer",
    "cocemos",
    "fries",
    "frie",
    "frien",
    "freir",
    "freimos",
    "sofrie",
    "sofries",
    "sofrien",
    "sofreir",
    "sofreimos",
    "hierve",
    "hierven",
    "calentar",
    "calienta",
    "calientan",
    "calentamos",
    "precalienta",
    "precalientas",
    "pon",
    "pone",
    "ponen",
    "pones",
    "pongo",
    "poner",
    "ponemos",
    "remueve",
    "remueven",
    "remueves",
    "remover",
    "removemos",
    "sirve",
    "sirven",
    "servir",
    "servimos",
    "vierte",
    "vierten",
    "verter",
    "vertemos",
    "cuela",
    "salpimienta",
    "mete",
    "metes",
    "metemos",
    "meten",
    "haces",
    "hacemos",
    "hacer",
    "vuelve",
    "volver",
    "damos",
    "dar",
    "moler",
    "cogemos",
    "coges",
    "coger",
];

fn is_cooking_verb(norm: &str) -> bool {
    let known = |form: &str| {
        IRREGULAR_VERBS.contains(&form)
            || VERBS.iter().any(|verb| {
                let (stem, ending) = verb.split_at(verb.len() - 2);
                let Some(tail) = form.strip_prefix(stem) else {
                    return false;
                };
                match ending {
                    "ar" => matches!(tail, "ar" | "a" | "an" | "as" | "amos"),
                    "er" => matches!(tail, "er" | "e" | "en" | "es" | "emos"),
                    _ => matches!(tail, "ir" | "e" | "en" | "es" | "imos"),
                }
            })
    };
    known(norm)
        || ["las", "los", "la", "lo", "le", "les", "se"]
            .iter()
            .any(|end| {
                norm.strip_suffix(end)
                    .is_some_and(|base| base.len() > 2 && known(base))
            })
}

/// Empiezan un paso nuevo. Las de la primera lista sobran en el texto; las de la segunda se quedan.
const STEP_MARKERS: &[&str] = &[
    "lo primero de todo",
    "lo primero es",
    "lo primero",
    "primero de todo",
    "primero",
    "lo siguiente",
    "y por ultimo",
    "por ultimo",
    "y luego",
    "luego",
    "y despues",
    "a continuacion",
    "seguidamente",
    "y entonces",
    "entonces",
    "y ya",
    "ya por ultimo",
];
const STEP_OPENERS: &[&str] = &[
    "despues",
    "al final",
    "y al final",
    "aparte",
    "mientras tanto",
    "al dia siguiente",
];
const STEP_LEADS: &[&str] = &[
    "se hace asi",
    "la preparacion es",
    "la preparacion",
    "preparacion",
    "lo primero de todo",
    "lo primero que haces es",
    "lo primero que hacemos es",
    "lo primero que hay que hacer es",
    "lo primero es",
    "lo primero",
    "primero de todo",
    "primero",
    "lo siguiente es",
    "lo siguiente",
    "por ultimo",
    "luego",
    "a continuacion",
    "seguidamente",
    "entonces",
    "y",
    "ya",
    "pues",
];
/// Tras estas palabras un verbo de cocina sigue dentro del mismo paso.
const KEEPS_STEP: &[&str] = &[
    "que", "a", "de", "para", "sin", "hay", "se", "lo", "la", "los", "las", "al", "hasta", "vamos",
    "deja", "dejar", "dejamos", "dejas", "tiene", "debe", "pueden", "puede", "puedes", "cuando",
    "mientras", "si", "no", "el", "un", "una", "en", "y", "o", "ni", "con", "empieza", "empiece",
    "volver", "vuelve", "va", "van", "mas", "le", "les", "te", "nos",
];

/// Si en `at` empieza una acción: «cortas», «se cortan», «las cortas».
fn opens_action(words: &[Word], at: usize) -> bool {
    let verb_at = |i: usize| words.get(i).is_some_and(|w| is_cooking_verb(&w.norm));
    let pronouns = ["lo", "la", "los", "las", "le", "les"];
    let reflexive = is_one_of(words.get(at), &["se"]);
    // «la tapa» y «la cocina» son nombres.
    let noun = is_one_of(words.get(at + 1), &["tapa", "cocina", "pica", "asa"]);
    verb_at(at)
        || (reflexive && verb_at(at + 1))
        || (reflexive && is_one_of(words.get(at + 1), &pronouns) && verb_at(at + 2))
        || (is_one_of(words.get(at), &pronouns) && verb_at(at + 1) && !noun)
}

fn starts_step(words: &[Word], start: usize, at: usize) -> bool {
    let before = &words[at - 1];
    if before.pause == Pause::Stop {
        return true;
    }
    if before.norm == "hasta" {
        return false;
    }
    if before.norm != "y"
        && (any_phrase_at(words, at, STEP_MARKERS).is_some()
            || any_phrase_at(words, at, STEP_OPENERS).is_some())
    {
        return true;
    }
    if before.norm == "y" && any_phrase_at(words, at, STEP_MARKERS).is_some() {
        return true;
    }
    let length = at - start;
    let ahead = |from: usize, to: usize| {
        words
            .iter()
            .take(to)
            .skip(from)
            .any(|w| is_cooking_verb(&w.norm))
    };
    // «cuando esté dorada, echamos…» abre un paso; «retirar cuando hierva», no.
    if is_one_of(words.get(at), &["cuando", "mientras"])
        || phrase_at(words, at, "una vez").is_some()
    {
        return length >= 3 && ahead(at + 2, at + 9);
    }
    if !opens_action(words, at) {
        return false;
    }
    if any_phrase_at(words, start, STEP_OPENERS) == Some(at - start) {
        // «Al día siguiente» necesita la acción que viene detrás.
        return false;
    }
    let waiting = (start.max(at.saturating_sub(6))..at)
        .rev()
        .find(|&i| is_one_of(words.get(i), &["cuando", "mientras", "vez", "si"]));
    if waiting.is_some_and(|i| !words[i..at].iter().any(|w| is_cooking_verb(&w.norm))) {
        // Es la acción de la frase que empezó con «cuando».
        return false;
    }
    if before.pause == Pause::Comma {
        return length >= 6;
    }
    if before.norm == "y" {
        return length >= 12;
    }
    length >= 3 && !KEEPS_STEP.contains(&before.norm.as_str())
}

fn step_lines(words: &[Word]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut push = |from: usize, to: usize| {
        let step = strip(&words[from..to], STEP_LEADS, ENDINGS);
        if !step.is_empty() {
            lines.push(sentence(step));
        }
    };
    let mut start = 0;
    for at in 1..words.len() {
        if starts_step(words, start, at) {
            push(start, at);
            start = at;
        }
    }
    if start < words.len() {
        push(start, words.len());
    }
    lines
}

// --- Nombre ---

const TITLE_LEADS: &[&str] = &[
    "te voy a contar como se hacen",
    "te voy a contar como se hace",
    "te voy a contar como hago",
    "te voy a contar",
    "os voy a contar",
    "voy a contar",
    "vamos a hacer",
    "voy a hacer",
    "esto es",
    "esta es",
    "es la receta de",
    "la receta es",
    "la receta se llama",
    "la receta de",
    "receta de",
    "una receta de",
    "el plato se llama",
    "el plato es",
    "se llaman",
    "se llama",
    "se hacen",
    "se hace",
    "como se hacen",
    "como se hace",
    "son",
    "es",
    "unas",
    "unos",
    "una",
    "un",
    "hoy",
];

fn title_line(words: &[Word]) -> String {
    sentence(strip(words, TITLE_LEADS, ENDINGS))
}

// --- Entrada pública ---

fn prepared(text: &str, in_steps: bool) -> Vec<Word> {
    write_numbers(drop_fillers(words_of(text)), in_steps)
}

/// Ordena lo dictado para un campo de la receta.
#[must_use]
pub fn tidy_dictation(
    section: DictationSection,
    text: &str,
    catalog: &FoodCatalogIndex,
) -> TidyDictation {
    match section {
        DictationSection::Title => {
            let mut words = drop_fillers(words_of(text));
            let mut counted = write_numbers(words.clone(), false);
            let servings = take_servings(&mut counted);
            if servings.is_some() {
                words = counted;
            }
            TidyDictation {
                text: title_line(&words),
                servings,
            }
        }
        DictationSection::Ingredients => {
            let mut words = prepared(text, false);
            let servings = take_servings(&mut words);
            let words = apply_ingredient_corrections(words);
            TidyDictation {
                text: ingredient_lines(&words, catalog).join("\n"),
                servings,
            }
        }
        DictationSection::Steps => {
            let words = apply_step_corrections(prepared(text, true));
            TidyDictation {
                text: step_lines(&words).join("\n"),
                servings: None,
            }
        }
        DictationSection::Note | DictationSection::Free => {
            let words = drop_fillers(words_of(text));
            let mut out = String::new();
            for part in words.split_inclusive(|w| w.pause == Pause::Stop) {
                if !out.is_empty() {
                    out.push_str(". ");
                }
                out.push_str(&sentence(part));
            }
            TidyDictation {
                text: out,
                servings: None,
            }
        }
    }
}

const INGREDIENT_CUES: &[&str] = &[
    "los ingredientes",
    "ingredientes",
    "lleva",
    "llevan",
    "necesitas",
    "necesitamos",
    "se necesita",
    "se necesitan",
    "hace falta",
    "hacen falta",
    "vas a necesitar",
    "le pongo",
];
const STEP_CUES: &[&str] = &[
    "se hace",
    "se hacen",
    "la preparacion",
    "preparacion",
    "lo primero",
    "primero",
    "como se hace",
    "para hacerlo",
    "para hacerla",
    "para hacerlas",
    "para hacerlos",
];

/// Reparte una receta contada de corrido en nombre, ingredientes y pasos.
#[must_use]
pub fn arrange_dictation(text: &str, catalog: &FoodCatalogIndex) -> ArrangedDictation {
    let words = drop_fillers(words_of(text));
    let starts_quantity = |at: usize| {
        spoken_number(&words, at).is_some()
            || quarter_measure(&words, at).is_some()
            || starts_amount(&words, at)
    };
    // El nombre va primero, así que lo que se busca empieza al menos en la segunda palabra.
    let mut intro = 0;
    while let Some(used) = any_phrase_at(&words, intro, TITLE_LEADS) {
        intro += used;
    }
    let after_title = (intro + 1).min(words.len());
    let cue = (intro..words.len()).find(|&i| any_phrase_at(&words, i, INGREDIENT_CUES).is_some());
    let first_amount = (after_title..words.len()).find(|&i| {
        starts_quantity(i) && !is_one_of(words.get(i - 1), &["para", "somos", "de", "a"])
    });
    let ingredients_at = cue.or(first_amount);

    let search_from = ingredients_at.map_or(after_title, |i| i + 1);
    let steps_at = (search_from..words.len()).find(|&i| {
        any_phrase_at(&words, i, STEP_CUES).is_some()
            || (opens_action(&words, i)
                && !is_one_of(
                    words.get(i - 1),
                    &["para", "de", "a", "sin", "que", "hay", "con", "del"],
                ))
    });
    let end = words.len();
    let title_end = ingredients_at.or(steps_at).unwrap_or(end);
    let part = |from: usize, to: usize| -> String {
        words[from..to]
            .iter()
            .map(|w| {
                let mark = match w.pause {
                    Pause::None => " ",
                    Pause::Comma => ", ",
                    Pause::Stop => ". ",
                };
                format!("{}{mark}", w.text)
            })
            .collect()
    };
    let title = tidy_dictation(DictationSection::Title, &part(0, title_end), catalog);
    let ingredients = ingredients_at.map_or_else(TidyDictation::default, |from| {
        let to = steps_at.unwrap_or(end);
        tidy_dictation(DictationSection::Ingredients, &part(from, to), catalog)
    });
    let steps = steps_at.map_or_else(TidyDictation::default, |from| {
        // «Se hace así: …» es un anuncio; «se hace la bechamel» ya es un paso.
        let announced = any_phrase_at(&words, from, &["se hacen", "se hace", "como se hace"])
            .map(|used| from + used)
            .filter(|&next| words[next - 1].pause != Pause::None || opens_action(&words, next));
        let text = part(announced.unwrap_or(from), end);
        tidy_dictation(DictationSection::Steps, &text, catalog)
    });
    let servings = title.servings.or(ingredients.servings);
    ArrangedDictation {
        fields: WrittenRecipe {
            title: title.text,
            servings: servings.unwrap_or(DEFAULT_SERVINGS),
            ingredients: ingredients.text,
            steps: steps.text,
            note: String::new(),
        },
        servings,
    }
}

/// Lo que falta por decir, como preguntas. No impide guardar.
#[must_use]
pub fn review_marks(
    fields: &WrittenRecipe,
    servings_said: bool,
    catalog: &FoodCatalogIndex,
) -> Vec<DictationReviewMark> {
    let mark = |field, question: String| DictationReviewMark {
        field,
        ingredient_id: None,
        question,
    };
    let mut marks = Vec::new();
    if fields.title.trim().is_empty() {
        marks.push(mark(
            DictationReviewField::Title,
            "¿Cómo se llama el plato?".to_string(),
        ));
    }
    if !servings_said {
        marks.push(mark(
            DictationReviewField::Servings,
            "¿Para cuántas personas es?".to_string(),
        ));
    }
    if fields.ingredients.trim().is_empty() {
        marks.push(mark(
            DictationReviewField::Ingredient,
            "¿Qué ingredientes lleva?".to_string(),
        ));
    }
    for line in fields.ingredients.lines().map(str::trim) {
        let words = words_of(line);
        let has_amount = words.iter().any(Word::is_number)
            || starts_amount(&words, 0)
            || spoken_number(&words, 0).is_some()
            || line.to_lowercase().contains("al gusto");
        // La sal, las especias y el aceite se echan a ojo: preguntar por ellos cansa.
        let by_eye = catalog.resolve_food(line).is_some_and(|food| {
            food.culinary_role == CulinaryRole::Spice
                || food.food_id == "agua"
                || normalize_search_text(line).contains("aceite")
        });
        if !words.is_empty() && !has_amount && !by_eye {
            marks.push(mark(
                DictationReviewField::IngredientQuantity,
                format!("¿Qué cantidad de {}?", line.to_lowercase()),
            ));
        }
    }
    if fields.steps.trim().is_empty() {
        marks.push(mark(
            DictationReviewField::Steps,
            "¿Cómo se hace?".to_string(),
        ));
    }
    marks
}
