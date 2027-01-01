//! Tipos del dictado de recetas por voz (`SPEC.md` §6.6).
//!
//! El sistema operativo transcribe en el dispositivo; aquí solo se conserva el texto, nunca el audio.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::DomainError;

/// Idioma por defecto del dictado.
pub const DEFAULT_DICTATION_LOCALE: &str = "es-ES";

/// A partir de esta longitud la transcripción se estructura por secciones (`SPEC.md` §6.6, punto 4).
pub const DICTATION_SECTIONED_THRESHOLD_CHARS: usize = 2_500;

/// Parte de la receta a la que pertenece un tramo dictado.
///
/// En el dictado guiado cada pregunta fija la sección; en el modo libre todo llega como `Free`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationSection {
    Title,
    Ingredients,
    Steps,
    Free,
    /// Truco o nota, al corregir una receta. No se guarda en el borrador de un dictado guiado.
    Note,
}

impl DictationSection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Ingredients => "ingredients",
            Self::Steps => "steps",
            Self::Free => "free",
            Self::Note => "note",
        }
    }
}

impl fmt::Display for DictationSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DictationSection {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "title" => Ok(Self::Title),
            "ingredients" => Ok(Self::Ingredients),
            "steps" => Ok(Self::Steps),
            "free" => Ok(Self::Free),
            "note" => Ok(Self::Note),
            other => Err(DomainError::UnknownEnumValue {
                field: "dictation_section".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Tramo de texto que el motor de voz dio por terminado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationSegment {
    pub section: DictationSection,
    pub text: String,
    /// Confianza entre 0 y 1. No todos los motores la devuelven.
    #[serde(default)]
    pub confidence: Option<f32>,
}

/// Transcripción completa de una receta dictada, en el orden en que se dijo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationTranscript {
    /// Idioma del dictado, por ejemplo `"es-ES"`.
    pub locale: String,
    pub segments: Vec<DictationSegment>,
}

impl Default for DictationTranscript {
    fn default() -> Self {
        Self::new(DEFAULT_DICTATION_LOCALE)
    }
}

impl DictationTranscript {
    pub fn new(locale: &str) -> Self {
        Self {
            locale: locale.to_string(),
            segments: Vec::new(),
        }
    }

    /// Transcripción de modo libre con un único tramo.
    pub fn free(text: &str) -> Self {
        let mut transcript = Self::default();
        transcript.push_segment(DictationSection::Free, text, None);
        transcript
    }

    /// Añade un tramo. Los tramos sin texto se ignoran.
    pub fn push_segment(&mut self, section: DictationSection, text: &str, confidence: Option<f32>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        self.segments.push(DictationSegment {
            section,
            text: trimmed.to_string(),
            confidence,
        });
    }

    /// Quita todos los tramos de una sección (acción «Repetir»). Devuelve cuántos quitó.
    pub fn clear_section(&mut self, section: DictationSection) -> usize {
        let before = self.segments.len();
        self.segments.retain(|segment| segment.section != section);
        before - self.segments.len()
    }

    /// `true` si no hay ningún tramo con texto.
    pub fn is_empty(&self) -> bool {
        self.segments
            .iter()
            .all(|segment| segment.text.trim().is_empty())
    }

    /// Texto de una sección, con sus tramos unidos por un espacio en el orden dictado.
    pub fn section_text(&self, section: DictationSection) -> String {
        self.segments
            .iter()
            .filter(|segment| segment.section == section)
            .map(|segment| segment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// `true` si alguna sección guiada (título, ingredientes o pasos) tiene texto.
    pub fn has_guided_sections(&self) -> bool {
        self.segments.iter().any(|segment| {
            segment.section != DictationSection::Free && !segment.text.trim().is_empty()
        })
    }

    /// Todo lo dictado, en orden, unido por espacios. Es lo que muestra «Ver lo que dije».
    pub fn full_text(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Número de caracteres dictados, para decidir si se estructura por secciones.
    pub fn char_count(&self) -> usize {
        self.full_text().chars().count()
    }

    /// `true` si la transcripción supera el umbral y debe estructurarse por secciones.
    pub fn needs_sectioned_processing(&self) -> bool {
        self.char_count() > DICTATION_SECTIONED_THRESHOLD_CHARS
    }
}

/// Dato de la receta dictada al que se refiere una marca de revisión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationReviewField {
    /// No se dijo el nombre del plato.
    Title,
    /// No se dijo para cuántas personas es.
    Servings,
    /// El ingrediente no aparece en la transcripción.
    Ingredient,
    /// No se dijo la cantidad del ingrediente, o la cantidad no aparece en la transcripción.
    IngredientQuantity,
    /// No se dijo cómo se hace.
    Steps,
}

/// Dato que la persona debe confirmar o completar antes de dar la receta por buena.
///
/// Una marca no impide guardar: la receta se puede guardar sin responder (`UI_SPEC.md` §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictationReviewMark {
    pub field: DictationReviewField,
    /// `id` del ingrediente afectado, cuando la marca se refiere a uno.
    #[serde(default)]
    pub ingredient_id: Option<String>,
    /// Pregunta concreta en lenguaje llano, por ejemplo «¿Cuánta harina?».
    pub question: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_joins_segments_per_section_and_ignores_blank_ones() {
        let mut transcript = DictationTranscript::default();
        assert!(transcript.is_empty());
        transcript.push_segment(DictationSection::Title, "  tortilla de patatas ", Some(0.9));
        transcript.push_segment(DictationSection::Ingredients, "seis huevos", None);
        transcript.push_segment(DictationSection::Ingredients, "   ", None);
        transcript.push_segment(DictationSection::Ingredients, "un kilo de patatas", None);

        assert_eq!(transcript.locale, "es-ES");
        assert_eq!(transcript.segments.len(), 3);
        assert_eq!(
            transcript.section_text(DictationSection::Ingredients),
            "seis huevos un kilo de patatas"
        );
        assert_eq!(transcript.section_text(DictationSection::Steps), "");
        assert_eq!(
            transcript.full_text(),
            "tortilla de patatas seis huevos un kilo de patatas"
        );
        assert!(transcript.has_guided_sections());
        assert!(!transcript.needs_sectioned_processing());

        assert_eq!(transcript.clear_section(DictationSection::Ingredients), 2);
        assert_eq!(transcript.full_text(), "tortilla de patatas");
    }

    #[test]
    fn long_transcripts_are_flagged_for_sectioned_processing() {
        let long_text = "y se remueve despacio ".repeat(130);
        let transcript = DictationTranscript::free(&long_text);
        assert!(!transcript.has_guided_sections());
        assert!(transcript.char_count() > DICTATION_SECTIONED_THRESHOLD_CHARS);
        assert!(transcript.needs_sectioned_processing());
    }

    #[test]
    fn section_names_round_trip_and_serialize_in_snake_case() {
        for section in [
            DictationSection::Title,
            DictationSection::Ingredients,
            DictationSection::Steps,
            DictationSection::Free,
            DictationSection::Note,
        ] {
            assert_eq!(
                DictationSection::from_str(section.as_str()).ok(),
                Some(section)
            );
        }
        assert!(DictationSection::from_str("otra").is_err());

        let mark = DictationReviewMark {
            field: DictationReviewField::IngredientQuantity,
            ingredient_id: Some("ing-1".to_string()),
            question: "¿Cuánta harina?".to_string(),
        };
        let json = serde_json::to_string(&mark).expect("json");
        assert!(json.contains("\"ingredient_quantity\""));
        let back: DictationReviewMark = serde_json::from_str(&json).expect("back");
        assert_eq!(back, mark);
    }
}
