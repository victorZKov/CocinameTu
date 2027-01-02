use std::io::Read;

use ruzstd::decoding::StreamingDecoder;

use crate::CryptoError;

/// Límite defensivo contra bombas de descompresión (32 MiB por sobre o receta compartida).
pub const MAX_DECOMPRESSED_SHARE_BYTES: usize = 32 * 1024 * 1024;
/// Límite de un archivo `.cocina` descomprimido. Es mayor que el de un envío porque el archivo puede
/// llevar el recetario entero, y cada byte de foto ocupa unos 3,6 bytes en el JSON.
pub const MAX_DECOMPRESSED_COCINA_BYTES: usize = 256 * 1024 * 1024;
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

/// Ventana máxima que se acepta en una trama aunque `max_bytes` sea menor. `libzstd` declara hasta
/// 8 MiB de ventana con el nivel 19 (el del QR offline) cuando comprime sin conocer el tamaño de
/// la entrada, también para un payload de 1 KiB.
pub const ZSTD_MIN_ACCEPTED_WINDOW_BYTES: u64 = 8 * 1024 * 1024;

/// Tamaños que declara la cabecera de una trama Zstandard (RFC 8878 §3.1.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZstdFrameDeclaredSizes {
    /// Memoria que el decodificador debe conservar para poder decodificar la trama.
    pub window_bytes: u64,
    /// Tamaño descomprimido, si la trama lo declara.
    pub content_bytes: Option<u64>,
}

/// Lee la cabecera de una trama Zstandard sin decodificar ningún bloque.
///
/// Devuelve error si los bytes no empiezan por una trama Zstandard estándar o la cabecera está
/// truncada. Las tramas «saltables» y las que piden un diccionario se rechazan: ningún compresor
/// de este proyecto las produce.
pub fn read_zstd_frame_declared_sizes(frame: &[u8]) -> Result<ZstdFrameDeclaredSizes, CryptoError> {
    let malformed = |detail: &str| CryptoError::Decompression(detail.to_string());
    let truncated = || malformed("cabecera de trama Zstandard truncada");

    if frame.get(..4) != Some(RFC8878_ZSTD_MAGIC_LE.as_slice()) {
        return Err(malformed("los datos no empiezan por una trama Zstandard"));
    }
    let descriptor = *frame.get(4).ok_or_else(truncated)?;
    let content_size_flag = descriptor >> 6;
    let single_segment = descriptor & 0b0010_0000 != 0;
    if descriptor & 0b0000_1000 != 0 {
        return Err(malformed(
            "cabecera de trama Zstandard con bit reservado activo",
        ));
    }
    if descriptor & 0b0000_0011 != 0 {
        return Err(malformed("la trama Zstandard pide un diccionario"));
    }

    let mut pos = 5_usize;
    let mut window_bytes = None;
    if !single_segment {
        let window_descriptor = *frame.get(pos).ok_or_else(truncated)?;
        pos += 1;
        let window_log = 10 + u32::from(window_descriptor >> 3);
        let mantissa = u64::from(window_descriptor & 0b111);
        let window_base = 1_u64 << window_log;
        window_bytes = Some(window_base + (window_base / 8) * mantissa);
    }

    let content_size_len = match content_size_flag {
        0 => usize::from(single_segment),
        1 => 2,
        2 => 4,
        _ => 8,
    };
    let content_bytes = if content_size_len == 0 {
        None
    } else {
        let raw = frame
            .get(pos..pos + content_size_len)
            .ok_or_else(truncated)?;
        let mut le = [0_u8; 8];
        le[..content_size_len].copy_from_slice(raw);
        let value = u64::from_le_bytes(le);
        // Con 2 bytes el valor se guarda desplazado en 256.
        Some(if content_size_len == 2 {
            value + 256
        } else {
            value
        })
    };

    // Con `Single_Segment` no hay byte de ventana: la ventana es el contenido entero.
    let window_bytes = match (window_bytes, content_bytes) {
        (Some(window), _) => window,
        (None, Some(content)) => content,
        (None, None) => return Err(truncated()),
    };
    Ok(ZstdFrameDeclaredSizes {
        window_bytes,
        content_bytes,
    })
}

/// Descomprime una trama Zstandard RFC 8878 con el decodificador 100 % Rust puro `ruzstd` y
/// devuelve como mucho `max_bytes`.
///
/// Antes de decodificar se lee la cabecera de la trama y se rechaza con
/// [`CryptoError::DecompressionLimitExceeded`] la que declara más contenido que `max_bytes` o una
/// ventana mayor que `max(max_bytes, ZSTD_MIN_ACCEPTED_WINDOW_BYTES)`. El decodificador conserva en
/// memoria hasta una ventana completa antes de entregar el primer byte, así que sin esa
/// comprobación una trama de pocos kilobytes podía hacerle reservar mucho más que `max_bytes`.
/// La memoria que puede ocupar la descompresión queda acotada por
/// `max(max_bytes, ZSTD_MIN_ACCEPTED_WINDOW_BYTES)` más la salida.
pub fn decompress_zstd_bounded(
    compressed: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, CryptoError> {
    let declared = read_zstd_frame_declared_sizes(compressed)?;
    let max_bytes_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if declared
        .content_bytes
        .is_some_and(|content| content > max_bytes_u64)
        || declared.window_bytes > max_bytes_u64.max(ZSTD_MIN_ACCEPTED_WINDOW_BYTES)
    {
        return Err(CryptoError::DecompressionLimitExceeded { max_bytes });
    }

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

    /// Trama con ventana declarada `window_descriptor` y bloques `RLE_Block` que, al decodificarse,
    /// producen `output_len` bytes iguales. Ocupa 4 bytes por cada 128 KiB de salida.
    fn zstd_rle_frame(window_descriptor: u8, output_len: usize) -> Vec<u8> {
        let mut frame = RFC8878_ZSTD_MAGIC_LE.to_vec();
        frame.push(0x00); // sin Single_Segment, sin tamaño de contenido, sin diccionario
        frame.push(window_descriptor);
        let mut remaining = output_len;
        loop {
            let block = remaining.min(RFC8878_MAX_BLOCK_SIZE);
            remaining -= block;
            let last = u32::from(remaining == 0);
            // Block_Type = 1 (RLE_Block)
            let header = last | (1 << 1) | ((block as u32) << 3);
            frame.extend_from_slice(&header.to_le_bytes()[..3]);
            frame.push(0x5a);
            if remaining == 0 {
                break;
            }
        }
        frame
    }

    /// `Window_Descriptor` de una ventana de `1 << window_log` bytes.
    fn window_descriptor(window_log: u8) -> u8 {
        (window_log - 10) << 3
    }

    fn assert_limit_exceeded(result: Result<Vec<u8>, CryptoError>, max_bytes: usize) {
        match result {
            Err(CryptoError::DecompressionLimitExceeded {
                max_bytes: reported,
            }) => {
                assert_eq!(reported, max_bytes);
            }
            other => panic!(
                "se esperaba DecompressionLimitExceeded, se obtuvo {:?}",
                other.map(|v| v.len())
            ),
        }
    }

    #[test]
    fn frame_header_parser_reads_declared_sizes() {
        let kib = 1024_u64;
        let sample = pseudo_random_bytes(1024);

        // `libzstd` comprime sin conocer el tamaño: declara la ventana del nivel, no la del dato.
        assert_eq!(
            read_zstd_frame_declared_sizes(&compress_zstd(&sample).expect("nivel 3")),
            Ok(ZstdFrameDeclaredSizes {
                window_bytes: 2 * kib * kib,
                content_bytes: None
            })
        );
        assert_eq!(
            read_zstd_frame_declared_sizes(
                &compress_zstd_with_level(&sample, OFFLINE_QR_ZSTD_LEVEL).expect("nivel 19")
            ),
            Ok(ZstdFrameDeclaredSizes {
                window_bytes: ZSTD_MIN_ACCEPTED_WINDOW_BYTES,
                content_bytes: None
            })
        );
        assert_eq!(
            read_zstd_frame_declared_sizes(&compress_zstd_pure_rust(&sample)),
            Ok(ZstdFrameDeclaredSizes {
                window_bytes: 128 * kib,
                content_bytes: None
            })
        );
        // `Single_Segment`: la ventana es el contenido.
        assert_eq!(
            read_zstd_frame_declared_sizes(&encode_rfc8878_raw_frame(&sample).expect("raw")),
            Ok(ZstdFrameDeclaredSizes {
                window_bytes: 1024,
                content_bytes: Some(1024)
            })
        );
        // Mantisa: 1 GiB + 3/8 de 1 GiB.
        assert_eq!(
            read_zstd_frame_declared_sizes(&zstd_rle_frame(window_descriptor(30) | 3, 16))
                .map(|d| d.window_bytes),
            Ok((1_u64 << 30) + 3 * (1_u64 << 27))
        );
        // Tamaño de contenido de 2 bytes, guardado desplazado en 256.
        assert_eq!(
            read_zstd_frame_declared_sizes(&[0x28, 0xB5, 0x2F, 0xFD, 0x40, 0x50, 0x10, 0x00]),
            Ok(ZstdFrameDeclaredSizes {
                window_bytes: 1 << 20,
                content_bytes: Some(0x10 + 256)
            })
        );

        for malformed in [
            &b""[..],
            &b"no es zstd"[..],
            &[0x28, 0xB5, 0x2F, 0xFD][..],             // sin descriptor
            &[0x28, 0xB5, 0x2F, 0xFD, 0x00][..],       // falta el byte de ventana
            &[0x28, 0xB5, 0x2F, 0xFD, 0xA0, 0x01][..], // tamaño de contenido truncado
            &[0x28, 0xB5, 0x2F, 0xFD, 0x08, 0x50][..], // bit reservado
            &[0x28, 0xB5, 0x2F, 0xFD, 0x01, 0x50, 0x07][..], // pide diccionario
            &[0x50, 0x2A, 0x4D, 0x18, 0x00, 0x00, 0x00, 0x00][..], // trama saltable
        ] {
            assert!(
                matches!(
                    read_zstd_frame_declared_sizes(malformed),
                    Err(CryptoError::Decompression(_))
                ),
                "{malformed:02x?}"
            );
            assert!(matches!(
                decompress_zstd_bounded(malformed, 1024),
                Err(CryptoError::Decompression(_))
            ));
        }
    }

    #[test]
    fn bounded_decompress_rejects_oversized_window() {
        let qr_limit = 256 * 1024;

        // 3,2 KiB de trama que declaran 1 GiB de ventana y se expanden a 100 MiB.
        let bomb = zstd_rle_frame(window_descriptor(30), 100 * 1024 * 1024);
        assert!(bomb.len() < 4 * 1024);
        assert_limit_exceeded(decompress_zstd_bounded(&bomb, qr_limit), qr_limit);

        // La trama se rechaza por su cabecera, sin decodificar ningún bloque: la misma cabecera
        // seguida de un bloque de tipo reservado da el mismo error de límite, no un error de bloque.
        let mut invalid_block = zstd_rle_frame(window_descriptor(30), 16);
        invalid_block.truncate(6);
        invalid_block.extend_from_slice(&[0x07, 0x00, 0x00]); // Block_Type = 3 (reservado)
        assert_limit_exceeded(decompress_zstd_bounded(&invalid_block, qr_limit), qr_limit);

        // La primera ventana por encima del mínimo aceptado (16 MiB) también se rechaza…
        let sixteen_mib = zstd_rle_frame(window_descriptor(24), 1000);
        assert_limit_exceeded(decompress_zstd_bounded(&sixteen_mib, qr_limit), qr_limit);
        // …salvo que el propio tope la admita.
        assert_eq!(
            decompress_zstd_bounded(&sixteen_mib, MAX_DECOMPRESSED_SHARE_BYTES).expect("cabe"),
            vec![0x5a_u8; 1000]
        );

        // Con una ventana aceptada, el tope sobre la salida sigue aplicándose.
        let eight_mib_window = zstd_rle_frame(window_descriptor(23), 64 * 1024 * 1024);
        assert_limit_exceeded(
            decompress_zstd_bounded(&eight_mib_window, qr_limit),
            qr_limit,
        );
    }

    #[test]
    fn bounded_decompress_rejects_declared_content_over_limit() {
        let one_mib = 1024 * 1024;

        let two_mib_raw = encode_rfc8878_raw_frame(&vec![7_u8; 2 * one_mib]).expect("raw");
        assert_limit_exceeded(decompress_zstd_bounded(&two_mib_raw, one_mib), one_mib);

        // Cabecera que declara 1 GiB de contenido y no trae ningún bloque.
        let mut declared_only = RFC8878_ZSTD_MAGIC_LE.to_vec();
        declared_only.push(0xA0);
        declared_only.extend_from_slice(&(1_u32 << 30).to_le_bytes());
        assert_limit_exceeded(decompress_zstd_bounded(&declared_only, one_mib), one_mib);

        // Justo en el tope se acepta.
        let exact = encode_rfc8878_raw_frame(&vec![7_u8; one_mib]).expect("raw");
        assert_eq!(
            decompress_zstd_bounded(&exact, one_mib)
                .expect("cabe")
                .len(),
            one_mib
        );
    }

    #[test]
    fn bounded_decompress_accepts_frames_from_all_encoders() {
        for len in [1024_usize, 1024 * 1024, 8 * 1024 * 1024] {
            let data = b"Sofreir la cebolla a fuego lento. "
                .iter()
                .copied()
                .cycle()
                .take(len)
                .collect::<Vec<u8>>();
            for (encoder, frame) in [
                ("nivel por defecto", compress_zstd(&data).expect("nivel 3")),
                (
                    "nivel 19",
                    compress_zstd_with_level(&data, OFFLINE_QR_ZSTD_LEVEL).expect("nivel 19"),
                ),
                ("Rust puro", compress_zstd_pure_rust(&data)),
                (
                    "bloques sin comprimir",
                    encode_rfc8878_raw_frame(&data).expect("raw"),
                ),
            ] {
                // Con el tope exacto del contenido…
                assert_eq!(
                    decompress_zstd_bounded(&frame, len).expect(encoder),
                    data,
                    "{encoder}, {len} bytes"
                );
                // …y con el tope de los paquetes compartidos.
                assert_eq!(
                    decompress_zstd_bounded(&frame, MAX_DECOMPRESSED_SHARE_BYTES)
                        .expect(encoder)
                        .len(),
                    len
                );
            }
        }

        // El QR offline usa nivel 19 y un tope de 256 KiB: la ventana de 8 MiB que declara
        // `libzstd` para un payload de 1 KiB tiene que aceptarse.
        let qr_payload = b"{\"t\":\"Tortilla\"}".repeat(50);
        let qr_frame = compress_zstd_with_level(&qr_payload, OFFLINE_QR_ZSTD_LEVEL).expect("qr");
        assert_eq!(
            decompress_zstd_bounded(&qr_frame, 256 * 1024).expect("QR offline"),
            qr_payload
        );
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
