//! Reduce la foto de una receta al tamaño que admite un envío.

use std::io::Cursor;

use base64::Engine as _;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use recetario_crypto::cover_bytes_from_data_url;
use recetario_domain::MAX_COVER_WEBP_BYTES;

use crate::BASE64_STD;

/// Lado mayor y calidad de cada intento, de más a menos.
const ATTEMPTS: [(u32, u8); 4] = [(1000, 75), (1000, 60), (800, 55), (600, 50)];

/// Bytes WebP o JPEG de la foto guardada. `None` si no se puede leer: la receta se envía sin foto.
pub(super) fn cover_for_space(data_url: &str) -> Option<Vec<u8>> {
    if let Ok(bytes) = cover_bytes_from_data_url(data_url) {
        return Some(bytes);
    }
    let (_, payload) = data_url.split_once(";base64,")?;
    let original = image::load_from_memory(&BASE64_STD.decode(payload).ok()?).ok()?;
    ATTEMPTS.iter().find_map(|(side, quality)| {
        let reduced = if original.width().max(original.height()) > *side {
            original.resize(*side, *side, FilterType::Triangle)
        } else {
            original.clone()
        };
        let mut out = Cursor::new(Vec::new());
        reduced
            .to_rgb8()
            .write_with_encoder(JpegEncoder::new_with_quality(&mut out, *quality))
            .ok()?;
        let bytes = out.into_inner();
        (bytes.len() <= MAX_COVER_WEBP_BYTES).then_some(bytes)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_photo_is_reduced_to_a_jpeg_that_fits() {
        // Ruido: es lo que peor se comprime.
        let mut seed = 7_u32;
        let noisy = image::RgbImage::from_fn(1600, 1200, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgb([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8])
        });
        let mut png = Cursor::new(Vec::new());
        noisy
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("png");
        let url = format!(
            "data:image/png;base64,{}",
            BASE64_STD.encode(png.into_inner())
        );
        let cover = cover_for_space(&url).expect("foto reducida");
        assert!(cover.len() <= MAX_COVER_WEBP_BYTES);
        assert!(cover.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!(cover_for_space("data:image/png;base64,AAAA"), None);
    }
}
