use std::io::Read;

use ruzstd::decoding::StreamingDecoder;

use crate::CryptoError;

/// Límite defensivo contra bombas de descompresión (32 MiB por sobre o receta compartida).
pub const MAX_DECOMPRESSED_SHARE_BYTES: usize = 32 * 1024 * 1024;
const RFC8878_ZSTD_MAGIC_LE: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
const RFC8878_MAX_BLOCK_SIZE: usize = 128 * 1024;

/// Comprime bytes en formato estándar Zstandard (RFC 8878).
/// - En nativo (iOS, Android, macOS, Linux) usa `zstd` nivel 3.
/// - En `wasm32-unknown-unknown` emite tramas RFC 8878 100 % en Rust puro compatibles con `zstd` y `ruzstd`.
pub fn compress_zstd(input: &[u8]) -> Result<Vec<u8>, CryptoError> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        zstd::encode_all(input, 3).map_err(|e| CryptoError::Compression(e.to_string()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        encode_rfc8878_raw_frame(input)
    }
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
