use serde::{Deserialize, Serialize};

/// Umbral mínimo de resolución efectiva en puntos por pulgada para impresión editorial nítida (`SPEC.md` §6.5).
pub const MIN_PRINT_DPI: f64 = 220.0;

/// Resolución óptima estándar de fotomecánica / imprenta comercial (`UI_SPEC.md` §4.4).
pub const IDEAL_PRINT_DPI: f64 = 300.0;

/// Milímetros por pulgada internacional.
pub const MM_PER_INCH: f64 = 25.4;

/// Modo de disposición fotográfica asignado tras la auditoría de preimpresión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoLayoutMode {
    /// Sin fotografía adjunta: usa ornamento editorial limpio sin huecos grises.
    NoPhoto,
    /// Fotografía con `DPI >= 220` para la caja destacada completa.
    FullBleedHero,
    /// Fotografía antigua o de baja resolución (`DPI < 220` a ancho completo):
    /// se reduce automáticamente a marco compacto seguro o maquetación sin foto a sangre pixelada.
    SafeCompactFrame,
}

impl PhotoLayoutMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoPhoto => "no_photo",
            Self::FullBleedHero => "full_bleed_hero",
            Self::SafeCompactFrame => "safe_compact_frame",
        }
    }
}

/// Activo fotográfico asociado a una receta para preimpresión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookPhotoAsset {
    pub media_id: String,
    pub recipe_id: String,
    pub width_px: u32,
    pub height_px: u32,
    /// Bytes opcionales de la imagen (PNG, JPEG, GIF o WebP — convertido automáticamente a PNG) para incrustar en el PDF compilado por Typst.
    pub image_bytes: Option<Vec<u8>>,
    /// Extensión o formato informativo (`"png"`, `"jpg"`, `"gif"`, `"webp"`); el compilador detecta el formato real por cabecera.
    pub format_ext: String,
}

/// Aviso estructurado de baja resolución fotográfica para mostrar en `BookStudioView`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DpiWarning {
    pub recipe_id: String,
    pub recipe_title: String,
    pub media_id: String,
    pub width_px: u32,
    pub height_px: u32,
    pub target_box_width_mm: f64,
    pub target_box_height_mm: f64,
    pub effective_dpi: f64,
    pub minimum_required_dpi: f64,
    pub applied_layout: PhotoLayoutMode,
    pub message_es: String,
}

/// Resultado global del semáforo de auditoría fotográfica del proyecto de libro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DpiAuditReport {
    pub audited_photos: usize,
    pub minimum_observed_dpi: Option<f64>,
    pub all_pass_threshold: bool,
    pub warnings: Vec<DpiWarning>,
}

/// Calcula los DPI efectivos reales de una imagen `(width_px, height_px)` impresa en una caja física `(box_width_mm, box_height_mm)`.
pub fn compute_effective_dpi(
    width_px: u32,
    height_px: u32,
    box_width_mm: f64,
    box_height_mm: f64,
) -> f64 {
    if width_px == 0 || height_px == 0 || box_width_mm <= 0.0 || box_height_mm <= 0.0 {
        return 0.0;
    }
    let width_inches = box_width_mm / MM_PER_INCH;
    let height_inches = box_height_mm / MM_PER_INCH;
    let dpi_x = f64::from(width_px) / width_inches;
    let dpi_y = f64::from(height_px) / height_inches;
    ((dpi_x.min(dpi_y)) * 10.0).round() / 10.0
}

/// Audita un activo fotográfico contra la caja destacada del libro (por defecto `132 x 48 mm` en formato `170x240mm`).
pub fn audit_photo_for_box(
    recipe_title: &str,
    photo: &BookPhotoAsset,
    box_width_mm: f64,
    box_height_mm: f64,
) -> (PhotoLayoutMode, f64, Option<DpiWarning>) {
    let (w, h) = if photo.width_px > 0 && photo.height_px > 0 {
        (photo.width_px, photo.height_px)
    } else if let Some(ref bytes) = photo.image_bytes {
        inspect_image_dimensions(bytes).unwrap_or((photo.width_px, photo.height_px))
    } else {
        (0, 0)
    };

    let dpi = compute_effective_dpi(w, h, box_width_mm, box_height_mm);
    if dpi >= MIN_PRINT_DPI {
        (PhotoLayoutMode::FullBleedHero, dpi, None)
    } else {
        let applied = PhotoLayoutMode::SafeCompactFrame;
        let warning = DpiWarning {
            recipe_id: photo.recipe_id.clone(),
            recipe_title: recipe_title.to_string(),
            media_id: photo.media_id.clone(),
            width_px: w,
            height_px: h,
            target_box_width_mm: box_width_mm,
            target_box_height_mm: box_height_mm,
            effective_dpi: dpi,
            minimum_required_dpi: MIN_PRINT_DPI,
            applied_layout: applied,
            message_es: format!(
                "La foto de «{recipe_title}» rinde {dpi:.0} DPI (< 220 DPI) a {box_width_mm:.0}×{box_height_mm:.0} mm; adaptada automáticamente a plantilla compacta segura sin pixelado."
            ),
        };
        (applied, dpi, Some(warning))
    }
}

/// Inspector ligero en Rust puro de dimensiones `(width_px, height_px)` para cabeceras PNG, JPEG y WebP.
pub fn inspect_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // 1. PNG: firma de 8 bytes + chunk IHDR con width (bytes 16..20 BE) y height (bytes 20..24 BE)
    if bytes.len() >= 24 && bytes.get(..8) == Some(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }

    // 2. WebP (RIFF....WEBP)
    if bytes.len() >= 30 && bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        match bytes.get(12..16) {
            Some(b"VP8 ") if bytes.get(23..26) == Some(&[0x9D, 0x01, 0x2A]) => {
                let w = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF);
                let h = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF);
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
            Some(b"VP8L") if bytes.len() >= 25 && bytes[20] == 0x2F => {
                let b0 = u32::from(bytes[21]);
                let b1 = u32::from(bytes[22]);
                let b2 = u32::from(bytes[23]);
                let b3 = u32::from(bytes[24]);
                let w = 1 + (b0 | ((b1 & 0x3F) << 8));
                let h = 1 + ((b1 >> 6) | (b2 << 2) | ((b3 & 0x0F) << 10));
                return Some((w, h));
            }
            Some(b"VP8X") => {
                let w = 1
                    + (u32::from(bytes[24])
                        | (u32::from(bytes[25]) << 8)
                        | (u32::from(bytes[26]) << 16));
                let h = 1
                    + (u32::from(bytes[27])
                        | (u32::from(bytes[28]) << 8)
                        | (u32::from(bytes[29]) << 16));
                return Some((w, h));
            }
            _ => {}
        }
    }

    // 3. JPEG (marcadores SOF0..SOF3 / SOF5..SOF15)
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut idx = 2usize;
        while idx + 9 < bytes.len() {
            if bytes[idx] != 0xFF {
                idx += 1;
                continue;
            }
            while idx < bytes.len() && bytes[idx] == 0xFF {
                idx += 1;
            }
            if idx >= bytes.len() {
                break;
            }
            let marker = bytes[idx];
            idx += 1;
            if marker == 0xD8 || marker == 0xD9 || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            if idx + 2 > bytes.len() {
                break;
            }
            let seg_len = usize::from(u16::from_be_bytes([bytes[idx], bytes[idx + 1]]));
            if seg_len < 2 || idx + seg_len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && idx + 7 <= bytes.len() {
                let h = u32::from(u16::from_be_bytes([bytes[idx + 3], bytes[idx + 4]]));
                let w = u32::from(u16::from_be_bytes([bytes[idx + 5], bytes[idx + 6]]));
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
            idx += seg_len;
        }
    }

    None
}
