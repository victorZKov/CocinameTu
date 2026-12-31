use std::io::Read;

use ruzstd::decoding::StreamingDecoder;

use crate::CryptoError;

/// Límite defensivo contra bombas de descompresión (32 MiB por sobre o receta compartida).
pub const MAX_DECOMPRESSED_SHARE_BYTES: usize = 32 * 1024 * 1024;
const RFC8878_ZSTD_MAGIC_LE: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
const RFC8878_MAX_BLOCK_SIZE: usize = 128 * 1024;

/// Nivel `zstd` por defecto de los paquetes compartidos y backups (`SHARING_SPEC.md` §2).
pub const DEFAULT_ZSTD_LEVEL: i32 = 3;
/// Nivel `zstd` del Canal C (QR directo offline): el payload es de ~1 KB y tiene un tope de 1.200 bytes,
/// así que se prioriza el tamaño sobre la velocidad.
pub const OFFLINE_QR_ZSTD_LEVEL: i32 = 19;

/// Comprime bytes en formato estándar Zstandard (RFC 8878) con el nivel por defecto (`DEFAULT_ZSTD_LEVEL`).
/// - En nativo (iOS, Android, macOS, Linux) usa `zstd` nivel 3.
/// - En `wasm32-unknown-unknown` usa el compresor en Rust puro de `ruzstd`, compatible con `zstd` y `ruzstd`.
pub fn compress_zstd(input: &[u8]) -> Result<Vec<u8>, CryptoError> {
    compress_zstd_with_level(input, DEFAULT_ZSTD_LEVEL)
}

/// Igual que [`compress_zstd`] pero con nivel explícito.
/// En `wasm32-unknown-unknown` el nivel se ignora: se usa el compresor en Rust puro de `ruzstd`
/// ([`compress_zstd_pure_rust`]), que solo implementa su nivel rápido.
pub fn compress_zstd_with_level(input: &[u8], level: i32) -> Result<Vec<u8>, CryptoError> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        zstd::encode_all(input, level).map_err(|e| CryptoError::Compression(e.to_string()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = level;
        Ok(compress_zstd_pure_rust(input))
    }
}

/// Comprime con el codificador Zstandard 100 % Rust de `ruzstd` (sin FFI en C), que es el que usa el
/// navegador. La salida es una trama RFC 8878 estándar que descomprimen tanto `ruzstd` como `libzstd`.
/// Comprime menos que `libzstd`, pero lo suficiente para que una receta de texto quepa en el QR offline.
pub fn compress_zstd_pure_rust(input: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(input, ruzstd::encoding::CompressionLevel::Fastest)
}

/// Emite una trama Zstandard RFC 8878 válida usando bloques `Raw_Block` (100 % Rust puro sin FFI en C).
pub fn encode_rfc8878_raw_frame(input: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let total_len = u32::try_from(input.len())
        .map_err(|_| CryptoError::Compression("payload supera 4 GiB".to_string()))?;

    let num_blocks = if input.is_empty() {
        1
    } else {
        input.len().div_ceil(RFC8878_MAX_BLOCK_SIZE)
    };
    let mut out = Vec::with_capacity(9 + num_blocks * 3 + input.len());

    // 1. Magic Number (0xFD2FB528 LE)
    out.extend_from_slice(&RFC8878_ZSTD_MAGIC_LE);
    // 2. Frame_Header_Descriptor: FCS_Flag=2 (4 bytes FCS) | Single_Segment_Flag=1 -> 0xA0
    out.push(0xA0);
    // 3. Frame_Content_Size (4 bytes LE)
    out.extend_from_slice(&total_len.to_le_bytes());

    // 4. Bloques de datos (máx. 128 KiB cada uno)
    if input.is_empty() {
        // Last_Block = 1, Block_Type = 0 (Raw_Block), Block_Size = 0
        out.extend_from_slice(&[0x01, 0x00, 0x00]);
        return Ok(out);
    }

    let chunks: Vec<&[u8]> = input.chunks(RFC8878_MAX_BLOCK_SIZE).collect();
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = idx + 1 == chunks.len();
        let last_bit: u32 = u32::from(is_last);
        let block_size = u32::try_from(chunk.len())
            .map_err(|_| CryptoError::Compression("bloque inválido".to_string()))?;
        let header: u32 = last_bit | (block_size << 3); // Block_Type = 0 (Raw_Block)
        let hb = header.to_le_bytes();
        out.extend_from_slice(&[hb[0], hb[1], hb[2]]);
        out.extend_from_slice(chunk);
    }

    Ok(out)
}

/// Descomprime una trama Zstandard RFC 8878 usando el decodificador 100 % Rust puro `ruzstd`
/// aplicando un techo estricto de memoria (`max_bytes`) frente a bombas de descompresión.
pub fn decompress_zstd_bounded(
    compressed: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, CryptoError> {
    let mut decoder =
        StreamingDecoder::new(compressed).map_err(|e| CryptoError::Decompression(e.to_string()))?;
    let mut out = Vec::new();
    let mut chunk = [0_u8; 16_384];

    loop {
        let n = decoder
            .read(&mut chunk)
            .map_err(|e| CryptoError::Decompression(e.to_string()))?;
        if n == 0 {
            break;
        }
        if out.len().saturating_add(n) > max_bytes {
            return Err(CryptoError::DecompressionLimitExceeded { max_bytes });
        }
        out.extend_from_slice(&chunk[..n]);
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pseudo_random_bytes(len: usize) -> Vec<u8> {
        let mut state: u32 = 0x9E37_79B9;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn pure_rust_compressor_roundtrips_with_both_decoders_and_actually_compresses() {
        let recipe_like =
            "{\"display_text\":\"2 cucharadas de aceite de oliva virgen extra\",\"quantity_value\":2.0}"
                .repeat(40)
                .into_bytes();
        let multi_block = b"Sofreir la cebolla a fuego lento. ".repeat(12_000); // > 128 KiB
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"a".to_vec(),
            recipe_like.clone(),
            multi_block,
            pseudo_random_bytes(70_000),
        ];

        for input in &cases {
            let compressed = compress_zstd_pure_rust(input);
            let via_ruzstd =
                decompress_zstd_bounded(&compressed, 4 * 1024 * 1024).expect("ruzstd decode");
            assert_eq!(
                &via_ruzstd,
                input,
                "ruzstd, entrada de {} bytes",
                input.len()
            );
            let via_libzstd = zstd::decode_all(compressed.as_slice()).expect("libzstd decode");
            assert_eq!(
                &via_libzstd,
                input,
                "libzstd, entrada de {} bytes",
                input.len()
            );
        }

        let compressed = compress_zstd_pure_rust(&recipe_like);
        assert!(
            compressed.len() * 3 < recipe_like.len(),
            "texto repetitivo de {} bytes debería reducirse a menos de un tercio, quedó en {}",
            recipe_like.len(),
            compressed.len()
        );
    }

    #[test]
    fn explicit_level_output_is_readable_by_the_bounded_decoder() {
        let input = b"Receta de la abuela con azafran y pimenton de la Vera. ".repeat(200);
        for level in [DEFAULT_ZSTD_LEVEL, OFFLINE_QR_ZSTD_LEVEL] {
            let compressed = compress_zstd_with_level(&input, level).expect("compress");
            assert!(compressed.len() < input.len() / 4);
            assert_eq!(
                decompress_zstd_bounded(&compressed, 1024 * 1024).expect("decode"),
                input
            );
        }
        assert_eq!(
            decompress_zstd_bounded(&compress_zstd(&input).expect("compress"), 64),
            Err(CryptoError::DecompressionLimitExceeded { max_bytes: 64 })
        );
    }
}
