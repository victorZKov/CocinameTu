#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

#[cfg(feature = "pdf")]
pub mod compiler;
#[cfg(feature = "pdf")]
pub mod curation;
#[cfg(feature = "pdf")]
pub mod dpi;
pub mod print_provider;

use std::str::FromStr;

#[cfg(feature = "pdf")]
pub use compiler::{
    compile_book_pdfs, compile_book_pdfs_with_food_names, compute_cover_dimensions,
    compute_text_block_thickness_mm,
};
#[cfg(feature = "pdf")]
pub use curation::{
    curate_book_chapters, BookCurationOptions, CuratableRecipe, CuratedBookPlan,
    SAFE_ASSISTANT_BATCH_CHARS, SAFE_ASSISTANT_BATCH_RECIPES,
};
#[cfg(feature = "pdf")]
pub use dpi::{
    audit_photo_for_box, compute_effective_dpi, inspect_image_dimensions, BookPhotoAsset,
    DpiAuditReport, DpiWarning, PhotoLayoutMode, IDEAL_PRINT_DPI, MIN_PRINT_DPI, MM_PER_INCH,
};
pub use print_provider::{
    LocalEstimatorPrintProvider, PrintCheckoutRequest, PrintCheckoutResponse, PrintProvider,
    PrintProviderError, PrintQuoteRequest, PrintQuoteResponse,
};
use recetario_domain::{BookOutline, DomainError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Sangrado exterior estándar de imprenta profesional en milímetros (`SPEC.md` §6.5).
pub const BLEED_MM: f64 = 3.0;

/// Errores tipados y serializables del motor editorial `book-engine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum BookEngineError {
    #[error("error de dominio en receta del libro: {0}")]
    Domain(#[from] DomainError),

    #[error("no hay recetas seleccionadas para confeccionar el libro")]
    EmptyBookSelection,

    #[error("especificación editorial inválida: {0}")]
    InvalidSpecification(String),

    #[error("error de serialización de datos editoriales: {0}")]
    Serialization(String),

    #[error("error de compilación Typst: {0}")]
    TypstCompilation(String),
}

/// Formatos físicos de corte (`trim_size`) soportados por el motor editorial.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrimSize {
    /// Formato editorial clásico de recetario (`170 x 240 mm`, por defecto en `SPEC.md` §4).
    #[default]
    #[serde(rename = "editorial_170x240", alias = "editorial170x240")]
    Editorial170x240,
    /// Formato compacto A5 (`148 x 210 mm`).
    CompactA5,
    /// Formato cuadrado de mesa (`210 x 210 mm`).
    #[serde(rename = "square_210x210", alias = "square210x210")]
    Square210x210,
}

impl TrimSize {
    pub const fn dimensions_mm(self) -> (f64, f64) {
        match self {
            Self::Editorial170x240 => (170.0, 240.0),
            Self::CompactA5 => (148.0, 210.0),
            Self::Square210x210 => (210.0, 210.0),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Editorial170x240 => "170x240mm",
            Self::CompactA5 => "148x210mm",
            Self::Square210x210 => "210x210mm",
        }
    }
}

impl FromStr for TrimSize {
    type Err = BookEngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "170x240mm" | "editorial_170x240" | "b5" => Ok(Self::Editorial170x240),
            "148x210mm" | "compact_a5" | "a5" => Ok(Self::CompactA5),
            "210x210mm" | "square_210x210" | "square" => Ok(Self::Square210x210),
            other => Err(BookEngineError::InvalidSpecification(format!(
                "trim_size desconocido: '{other}'"
            ))),
        }
    }
}

/// Tipo de encuadernación con cálculo dinámico de margen interior (`gutter`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BindingType {
    /// Tapa dura cosida (`gutter = 22 mm`).
    #[default]
    Hardcover,
    /// Tapa blanda rústica (`gutter = 18 mm`).
    Paperback,
    /// Espiral metálica de cocina con margen ampliado para perforado (`gutter = 28 mm`).
    Coil,
}

impl BindingType {
    /// Margen interior (`gutter`) en milímetros sin contar el sangrado exterior de 3 mm.
    pub const fn gutter_mm(self) -> f64 {
        match self {
            Self::Paperback => 18.0,
            Self::Hardcover => 22.0,
            Self::Coil => 28.0,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hardcover => "hardcover",
            Self::Paperback => "paperback",
            Self::Coil => "coil",
        }
    }

    pub const fn label_es(self) -> &'static str {
        match self {
            Self::Hardcover => "Tapa Dura Cosida",
            Self::Paperback => "Tapa Blanda Editorial",
            Self::Coil => "Espiral de Cocina",
        }
    }
}

impl FromStr for BindingType {
    type Err = BookEngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hardcover" => Ok(Self::Hardcover),
            "paperback" => Ok(Self::Paperback),
            "coil" | "spiral" | "espiral" => Ok(Self::Coil),
            other => Err(BookEngineError::InvalidSpecification(format!(
                "binding_type desconocido: '{other}'"
            ))),
        }
    }
}

/// Familia visual de plantilla Typst en `assets/typst_templates/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BookTemplateStyle {
    #[default]
    ClassicFamily,
    ModernBento,
    KitchenCoil,
}

/// Especificación completa de un proyecto de libro lista para auditar y compilar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookProjectSpec {
    pub title: String,
    pub subtitle: Option<String>,
    pub dedication: Option<String>,
    #[serde(default)]
    pub trim_size: TrimSize,
    #[serde(default)]
    pub binding_type: BindingType,
    pub paper_ppi: u16,
    #[serde(default)]
    pub template_style: BookTemplateStyle,
    pub custom_outline: Option<BookOutline>,
}

impl Default for BookProjectSpec {
    fn default() -> Self {
        Self {
            title: "Las Recetas de Nuestra Familia".to_string(),
            subtitle: Some("Memoria culinaria hecha en casa".to_string()),
            dedication: None,
            trim_size: TrimSize::Editorial170x240,
            binding_type: BindingType::Hardcover,
            paper_ppi: 400,
            template_style: BookTemplateStyle::ClassicFamily,
            custom_outline: None,
        }
    }
}

impl BookProjectSpec {
    pub fn validate(&self) -> Result<(), BookEngineError> {
        if self.title.trim().is_empty() {
            return Err(BookEngineError::InvalidSpecification(
                "el título del libro no puede estar vacío".to_string(),
            ));
        }
        if !(100..=1_200).contains(&self.paper_ppi) {
            return Err(BookEngineError::InvalidSpecification(format!(
                "paper_ppi fuera de rango (100..=1200): {}",
                self.paper_ppi
            )));
        }
        Ok(())
    }
}

/// Geometría física verificada de `interior.pdf` en milímetros.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InteriorDimensions {
    pub trim_width_mm: f64,
    pub trim_height_mm: f64,
    pub bleed_mm: f64,
    pub page_width_mm: f64,
    pub page_height_mm: f64,
    pub gutter_mm: f64,
    pub outer_margin_mm: f64,
}

/// Geometría física verificada de `cover.pdf` (Contraportada + Lomo + Portada + Sangrado).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CoverDimensions {
    pub trim_width_mm: f64,
    pub trim_height_mm: f64,
    pub bleed_mm: f64,
    pub text_block_mm: f64,
    pub board_allowance_mm: f64,
    pub spine_width_mm: f64,
    pub spread_width_mm: f64,
    pub spread_height_mm: f64,
}

/// Paquete editorial resultante con ambos PDFs listos para imprenta y el informe de preimpresión.
#[cfg(feature = "pdf")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledBookBundle {
    pub interior_pdf: Vec<u8>,
    pub cover_pdf: Vec<u8>,
    pub interior_page_count: u32,
    pub interior_dimensions: InteriorDimensions,
    pub cover_dimensions: CoverDimensions,
    pub outline: BookOutline,
    pub dpi_report: DpiAuditReport,
    pub used_on_device_assistant: bool,
}

#[cfg(test)]
mod wire_tests {
    use super::*;

    /// Los nombres son los que envía la interfaz (`TrimSize` en `apps/ui-shared/src/types.ts`).
    #[test]
    fn trim_sizes_use_the_names_the_interface_sends() {
        let types = include_str!("../../../apps/ui-shared/src/types.ts");
        for (variant, expected_wire) in [
            (TrimSize::Editorial170x240, "editorial_170x240"),
            (TrimSize::CompactA5, "compact_a5"),
            (TrimSize::Square210x210, "square_210x210"),
        ] {
            let serialized = serde_json::to_string(&variant).expect("serialize TrimSize");
            assert_eq!(serialized, format!("\"{expected_wire}\""));
            assert!(
                types.contains(&format!("'{expected_wire}'")),
                "falta {expected_wire} en types.ts"
            );

            let deserialized: TrimSize =
                serde_json::from_str(&serialized).expect("deserialize TrimSize");
            assert_eq!(deserialized, variant);
        }

        // Compatibilidad hacia atrás con las cadenas heredadas sin guion bajo
        for (legacy_wire, expected_variant) in [
            ("\"editorial170x240\"", TrimSize::Editorial170x240),
            ("\"square210x210\"", TrimSize::Square210x210),
        ] {
            let deserialized: TrimSize =
                serde_json::from_str(legacy_wire).expect("deserialize legacy TrimSize alias");
            assert_eq!(deserialized, expected_variant);
        }
    }
}
