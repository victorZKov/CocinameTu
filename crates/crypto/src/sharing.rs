use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    ShareBundleV1, SharedRecipeEntry, StepItem, MAX_COVER_WEBP_BYTES, RECIPE_SCHEMA_VERSION_V1,
    SHARE_BUNDLE_VERSION_V1,
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    blake3_256, compress_zstd, compress_zstd_with_level, decode_base64url, decompress_zstd_bounded,
    decrypt_backup_with_passphrase, encode_base64url, encode_qr_svg_geometry,
    encrypt_backup_with_passphrase, fill_random_bytes, open_direct_share, seal_direct_share,
    Argon2BackupParams, CryptoError, ShareSymmetricKey, SharedRecipeBundle,
    MAX_DECOMPRESSED_COCINA_BYTES, OFFLINE_QR_ZSTD_LEVEL,
};

/// Tipo MIME oficial para paquetes familiares offline `.cocina` (`SHARING_SPEC.md` §3).
pub const COCINA_MIME_TYPE: &str = "application/vnd.cocinametu.bundle";
/// Cabecera de archivo `.cocina` comprimido con `zstd` en claro (legible sin servidor durante décadas).
pub const COCINA_PLAIN_MAGIC: &[u8; 8] = b"COCINA01";
/// Cabecera de archivo `.cocina` cifrado con contraseña (`Argon2id` + `XChaCha20-Poly1305`).
pub const COCINA_ENCRYPTED_MAGIC: &[u8; 8] = b"COCINAE1";
/// Prefijo canónico del Canal C (Código QR Directo Offline de pantalla a pantalla).
pub const OFFLINE_QR_PREFIX: &str = "COCINA1:";
/// Tamaño máximo permitido para un payload QR directo offline (`SHARING_SPEC.md` §3 Canal C).
pub const MAX_OFFLINE_QR_BYTES: usize = 1_200;

/// Resultado completo al sellar un `ShareBundleV1` para el Canal A (`https://cocinametu.es/s/{id}#{key}`).
pub struct SealedShareBundleV1 {
    pub opaque_blob: Vec<u8>,
    pub fragment_key_b64: String,
    pub delete_secret_b64: zeroize::Zeroizing<String>,
    pub delete_token_hash_b64: String,
}

/// Empaqueta, valida y cifra un `ShareBundleV1` (`1..N` recetas) con `zstd` + `BLAKE3` + `XChaCha20-Poly1305`,
/// generando además un `delete_secret` aleatorio de 32 bytes para poder revocar el enlace (`DELETE /v1/share/{id}`).
pub fn seal_share_bundle_v1(bundle: &ShareBundleV1) -> Result<SealedShareBundleV1, CryptoError> {
    bundle
        .validate()
        .map_err(|e| CryptoError::Serialization(e.to_string()))?;

    let mut json_bytes =
        serde_json::to_vec(bundle).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    let (opaque_blob, key) = seal_direct_share(&json_bytes)?;
    json_bytes.zeroize();

    let mut delete_raw = [0_u8; 32];
    fill_random_bytes(&mut delete_raw)?;
    let delete_token_hash_b64 = encode_base64url(&blake3_256(&delete_raw));
    let delete_secret_b64 = zeroize::Zeroizing::new(encode_base64url(&delete_raw));
    delete_raw.zeroize();

    Ok(SealedShareBundleV1 {
        opaque_blob,
        fragment_key_b64: key.to_base64url(),
        delete_secret_b64,
        delete_token_hash_b64,
    })
}

/// Descifra un blob opaco `/s/{id}#key` hacia `ShareBundleV1` (compatible hacia atrás con `SharedRecipeBundle` v0).
pub fn open_share_bundle_v1(
    opaque_blob: &[u8],
    key_fragment_b64: &str,
) -> Result<ShareBundleV1, CryptoError> {
    let key = ShareSymmetricKey::from_base64url(key_fragment_b64)?;
    let mut plain = open_direct_share(opaque_blob, &key)?;

    let parsed = match serde_json::from_slice::<ShareBundleV1>(&plain) {
        Ok(bundle) => {
            plain.zeroize();
            bundle
                .validate()
                .map_err(|e| CryptoError::Serialization(e.to_string()))?;
            bundle
        }
        Err(_) => {
            let legacy: SharedRecipeBundle = serde_json::from_slice(&plain)
                .map_err(|e| CryptoError::Serialization(e.to_string()))?;
            plain.zeroize();
            legacy
                .recipe
                .validate()
                .map_err(|e| CryptoError::Serialization(e.to_string()))?;
            ShareBundleV1 {
                bundle_version: SHARE_BUNDLE_VERSION_V1,
                bundle_title: None,
                shared_by: None,
                exported_at: 0,
                recipes: vec![SharedRecipeEntry {
                    doc: legacy.recipe,
                    cover_webp: legacy.cover_webp,
                }],
            }
        }
    };

    Ok(parsed)
}

// ============================================================================
// CANAL B: ARCHIVO OFFLINE `.cocina` (zstd + Argon2id / XChaCha20-Poly1305 opcional)
// ============================================================================

/// Indica si un archivo `.cocina` está protegido por contraseña (`COCINAE1`).
pub fn is_cocina_bundle_encrypted(bytes: &[u8]) -> bool {
    bytes.get(..8) == Some(COCINA_ENCRYPTED_MAGIC.as_slice())
}

/// Exporta un `ShareBundleV1` al formato binario offline `.cocina`.
/// - Si `passphrase` es `None` o vacía: escribe `COCINA01 || zstd(json)`.
/// - Si `passphrase` tiene contenido: escribe `COCINAE1 || Argon2id_XChaCha20Poly1305(zstd(json))`.
pub fn export_cocina_bundle(
    bundle: &ShareBundleV1,
    passphrase: Option<&str>,
    argon2_params: Argon2BackupParams,
) -> Result<Vec<u8>, CryptoError> {
    export_cocina_bundle_with_limit(
        bundle,
        passphrase,
        argon2_params,
        MAX_DECOMPRESSED_COCINA_BYTES,
    )
}

fn export_cocina_bundle_with_limit(
    bundle: &ShareBundleV1,
    passphrase: Option<&str>,
    argon2_params: Argon2BackupParams,
    max_bytes: usize,
) -> Result<Vec<u8>, CryptoError> {
    bundle
        .validate()
        .map_err(|e| CryptoError::Serialization(e.to_string()))?;
    let mut json_bytes =
        serde_json::to_vec(bundle).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    // Lo que no se podría volver a abrir no se exporta.
    if json_bytes.len() > max_bytes {
        let actual = json_bytes.len();
        json_bytes.zeroize();
        return Err(CryptoError::CocinaFileTooLarge { actual, max_bytes });
    }
    let mut compressed = compress_zstd(&json_bytes)?;
    json_bytes.zeroize();

    let clean_pass = passphrase.map(str::trim).filter(|p| !p.is_empty());
    if let Some(pw) = clean_pass {
        let encrypted = encrypt_backup_with_passphrase(&compressed, pw, argon2_params)?;
        compressed.zeroize();
        let mut out = Vec::with_capacity(COCINA_ENCRYPTED_MAGIC.len() + encrypted.len());
        out.extend_from_slice(COCINA_ENCRYPTED_MAGIC);
        out.extend_from_slice(&encrypted);
        Ok(out)
    } else {
        let mut out = Vec::with_capacity(COCINA_PLAIN_MAGIC.len() + compressed.len());
        out.extend_from_slice(COCINA_PLAIN_MAGIC);
        out.extend_from_slice(&compressed);
        Ok(out)
    }
}

/// Devuelve el contenido comprimido de un archivo `.cocina`, descifrándolo si lleva contraseña.
///
/// El resultado es `Zeroizing`: se borra de la memoria al destruirse, también cuando una etapa
/// posterior falla.
fn decrypt_cocina_payload(
    bytes: &[u8],
    passphrase: Option<&str>,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if bytes.len() < 16 {
        return Err(CryptoError::InvalidCocinaHeader);
    }

    if bytes.get(..8) == Some(COCINA_PLAIN_MAGIC.as_slice()) {
        Ok(Zeroizing::new(bytes[8..].to_vec()))
    } else if bytes.get(..8) == Some(COCINA_ENCRYPTED_MAGIC.as_slice()) {
        let pw = passphrase
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .ok_or(CryptoError::CocinaPassphraseRequired)?;
        decrypt_backup_with_passphrase(&bytes[8..], pw).map(Zeroizing::new)
    } else {
        Err(CryptoError::InvalidCocinaHeader)
    }
}

/// Importa y valida un archivo `.cocina` desde disco, AirDrop, WhatsApp o USB (100 % offline).
pub fn import_cocina_bundle(
    bytes: &[u8],
    passphrase: Option<&str>,
) -> Result<ShareBundleV1, CryptoError> {
    let zstd_payload = decrypt_cocina_payload(bytes, passphrase)?;
    // `Zeroizing`: el contenido descomprimido se borra también si el JSON no es válido.
    let plain = Zeroizing::new(decompress_zstd_bounded(
        &zstd_payload,
        MAX_DECOMPRESSED_COCINA_BYTES,
    )?);
    let bundle: ShareBundleV1 =
        serde_json::from_slice(&plain).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    bundle
        .validate()
        .map_err(|e| CryptoError::Serialization(e.to_string()))?;
    Ok(bundle)
}

// ============================================================================
// CANAL C: CÓDIGO QR DIRECTO OFFLINE DE PANTALLA A PANTALLA (`COCINA1:`)
// ============================================================================

/// Versión del formato compacto que viaja dentro del QR `COCINA1:`.
const OFFLINE_QR_WIRE_VERSION: u8 = 1;

/// Receta en formato posicional compacto para el QR offline. Se serializa como un array JSON sin nombres
/// de campo y sin identificadores (el receptor los genera al importar): con nombres e identificadores,
/// una receta casera corriente no cabe en los 1.200 bytes del canal.
///
/// Orden de campos: versión, título, nota, raciones, minutos de preparación, minutos de cocción,
/// dificultad, categoría, sabores `[dulce, salado, ácido, amargo, umami, picante]`, ingredientes, pasos
/// y `shared_by`.
#[derive(Serialize, Deserialize)]
struct QrRecipeWireV1(
    u8,
    String,
    Option<String>,
    u8,
    u16,
    u16,
    u8,
    u8,
    [u8; 6],
    Vec<QrIngredientWireV1>,
    Vec<QrStepWireV1>,
    Option<String>,
);

/// Ingrediente: texto, `canonical_food_id`, cantidad, unidad, gramos normalizados, modo de escalado y
/// opcional (`0`/`1`).
#[derive(Serialize, Deserialize)]
struct QrIngredientWireV1(
    String,
    Option<String>,
    Option<f64>,
    Option<String>,
    Option<f64>,
    u8,
    u8,
);

/// Paso: instrucción, temporizador en segundos y temperatura en °C. El número de paso es su posición.
#[derive(Serialize, Deserialize)]
struct QrStepWireV1(String, Option<u32>, Option<u16>);

const fn difficulty_code(value: Difficulty) -> u8 {
    match value {
        Difficulty::Easy => 0,
        Difficulty::Medium => 1,
        Difficulty::Hard => 2,
    }
}

fn difficulty_from_code(code: u8) -> Result<Difficulty, CryptoError> {
    match code {
        0 => Ok(Difficulty::Easy),
        1 => Ok(Difficulty::Medium),
        2 => Ok(Difficulty::Hard),
        other => Err(invalid_qr_code("dificultad", other)),
    }
}

const fn category_code(value: DishCategory) -> u8 {
    match value {
        DishCategory::Starter => 0,
        DishCategory::Main => 1,
        DishCategory::Soup => 2,
        DishCategory::Dessert => 3,
        DishCategory::Sauce => 4,
        DishCategory::Drink => 5,
    }
}

fn category_from_code(code: u8) -> Result<DishCategory, CryptoError> {
    match code {
        0 => Ok(DishCategory::Starter),
        1 => Ok(DishCategory::Main),
        2 => Ok(DishCategory::Soup),
        3 => Ok(DishCategory::Dessert),
        4 => Ok(DishCategory::Sauce),
        5 => Ok(DishCategory::Drink),
        other => Err(invalid_qr_code("categoría", other)),
    }
}

const fn scaling_code(value: ScalingMode) -> u8 {
    match value {
        ScalingMode::Linear => 0,
        ScalingMode::SublinearSpice => 1,
        ScalingMode::Leavening => 2,
        ScalingMode::FixedFrying => 3,
    }
}

fn scaling_from_code(code: u8) -> Result<ScalingMode, CryptoError> {
    match code {
        0 => Ok(ScalingMode::Linear),
        1 => Ok(ScalingMode::SublinearSpice),
        2 => Ok(ScalingMode::Leavening),
        3 => Ok(ScalingMode::FixedFrying),
        other => Err(invalid_qr_code("modo de escalado", other)),
    }
}

fn invalid_qr_code(field: &str, code: u8) -> CryptoError {
    CryptoError::InvalidOfflineQrPayload(format!("código de {field} desconocido: {code}"))
}

/// Serializa una receta al formato posicional compacto del QR (antes de comprimir).
fn encode_offline_qr_wire(
    recipe: &RecipeDocV1,
    shared_by: Option<&str>,
) -> Result<Vec<u8>, CryptoError> {
    let wire = QrRecipeWireV1(
        OFFLINE_QR_WIRE_VERSION,
        recipe.title.clone(),
        recipe.author_note.clone(),
        recipe.servings_base,
        recipe.prep_minutes,
        recipe.cook_minutes,
        difficulty_code(recipe.difficulty),
        category_code(recipe.category),
        [
            recipe.flavors.sweet,
            recipe.flavors.salty,
            recipe.flavors.sour,
            recipe.flavors.bitter,
            recipe.flavors.umami,
            recipe.flavors.spicy,
        ],
        recipe
            .ingredients
            .iter()
            .map(|i| {
                QrIngredientWireV1(
                    i.display_text.clone(),
                    i.canonical_food_id.clone(),
                    i.quantity_value,
                    i.quantity_unit.clone(),
                    i.normalized_grams,
                    scaling_code(i.scaling_mode),
                    u8::from(i.optional),
                )
            })
            .collect(),
        recipe
            .steps
            .iter()
            .map(|s| {
                QrStepWireV1(
                    s.instruction.clone(),
                    s.timer_seconds,
                    s.temperature_celsius,
                )
            })
            .collect(),
        shared_by
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
    );
    serde_json::to_vec(&wire).map_err(|e| CryptoError::Serialization(e.to_string()))
}

/// Reconstruye la receta y la atribución desde el formato posicional compacto, generando identificadores
/// nuevos para la receta y sus ingredientes.
fn decode_offline_qr_wire(json: &[u8]) -> Result<(RecipeDocV1, Option<String>), CryptoError> {
    let QrRecipeWireV1(
        version,
        title,
        author_note,
        servings_base,
        prep_minutes,
        cook_minutes,
        difficulty,
        category,
        [sweet, salty, sour, bitter, umami, spicy],
        ingredients,
        steps,
        shared_by,
    ) = serde_json::from_slice(json)
        .map_err(|e| CryptoError::InvalidOfflineQrPayload(e.to_string()))?;

    if version != OFFLINE_QR_WIRE_VERSION {
        return Err(CryptoError::InvalidOfflineQrPayload(format!(
            "versión de formato QR no soportada: {version}"
        )));
    }

    let ingredients = ingredients
        .into_iter()
        .map(
            |QrIngredientWireV1(text, food_id, qty, unit, grams, scaling, optional)| {
                Ok(IngredientItem {
                    id: new_uuid_v7(),
                    display_text: text,
                    canonical_food_id: food_id,
                    quantity_value: qty,
                    quantity_unit: unit,
                    normalized_grams: grams,
                    scaling_mode: scaling_from_code(scaling)?,
                    optional: optional != 0,
                })
            },
        )
        .collect::<Result<Vec<_>, CryptoError>>()?;

    let steps = steps
        .into_iter()
        .enumerate()
        .map(
            |(idx, QrStepWireV1(instruction, timer_seconds, temperature_celsius))| {
                let step_number = u16::try_from(idx + 1).map_err(|_| {
                    CryptoError::InvalidOfflineQrPayload("demasiados pasos".to_string())
                })?;
                Ok(StepItem {
                    step_number,
                    instruction,
                    timer_seconds,
                    temperature_celsius,
                })
            },
        )
        .collect::<Result<Vec<_>, CryptoError>>()?;

    let doc = RecipeDocV1 {
        schema_version: RECIPE_SCHEMA_VERSION_V1,
        id: new_uuid_v7(),
        title,
        author_note,
        servings_base,
        prep_minutes,
        cook_minutes,
        difficulty: difficulty_from_code(difficulty)?,
        category: category_from_code(category)?,
        flavors: FlavorProfile {
            sweet,
            salty,
            sour,
            bitter,
            umami,
            spicy,
        },
        ingredients,
        steps,
    };
    let shared_by = shared_by
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok((doc, shared_by))
}

/// Resultado de codificar una receta en un código QR directo offline (`<= 1.200 bytes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineQrEncoded {
    pub payload: String,
    pub byte_length: usize,
    pub view_box_size: i32,
    pub path_d: String,
}

/// Codifica una receta de texto (sin foto) en formato compacto, la comprime con `zstd` y genera un QR
/// directo offline `COCINA1:`, verificando que no supere los `1.200 bytes` (`SHARING_SPEC.md` §3 Canal C).
///
/// El QR no transporta identificadores: el receptor los genera al importar y reconoce la receta por su
/// título y contenido. Con `zstd` nativo caben recetas de unos 10 ingredientes y 6 pasos.
pub fn encode_offline_recipe_qr(
    recipe: &RecipeDocV1,
    shared_by: Option<&str>,
) -> Result<OfflineQrEncoded, CryptoError> {
    recipe
        .validate()
        .map_err(|e| CryptoError::Serialization(e.to_string()))?;

    let wire_json = encode_offline_qr_wire(recipe, shared_by)?;
    let compressed = compress_zstd_with_level(&wire_json, OFFLINE_QR_ZSTD_LEVEL)?;
    let payload = format!("{OFFLINE_QR_PREFIX}{}", encode_base64url(&compressed));
    let byte_length = payload.len();

    if byte_length > MAX_OFFLINE_QR_BYTES {
        return Err(CryptoError::OfflineQrTooLarge {
            actual: byte_length,
            max_bytes: MAX_OFFLINE_QR_BYTES,
        });
    }

    let geom = encode_qr_svg_geometry(&payload, 2)?;
    Ok(OfflineQrEncoded {
        payload,
        byte_length,
        view_box_size: geom.view_box_size,
        path_d: geom.path_d,
    })
}

/// Decodifica y valida sin conexión un código QR `COCINA1:` escaneado en pantalla.
pub fn decode_offline_recipe_qr(qr_text: &str) -> Result<ShareBundleV1, CryptoError> {
    let trimmed = qr_text.trim();
    let encoded_part = trimmed.strip_prefix(OFFLINE_QR_PREFIX).ok_or_else(|| {
        CryptoError::InvalidOfflineQrPayload("falta prefijo COCINA1:".to_string())
    })?;

    if trimmed.len() > MAX_OFFLINE_QR_BYTES * 2 {
        return Err(CryptoError::OfflineQrTooLarge {
            actual: trimmed.len(),
            max_bytes: MAX_OFFLINE_QR_BYTES,
        });
    }

    let compressed = decode_base64url(encoded_part)?;
    let decompressed = decompress_zstd_bounded(&compressed, 256 * 1024)?;
    let (doc, shared_by) = decode_offline_qr_wire(&decompressed)?;
    doc.validate()
        .map_err(|e| CryptoError::InvalidOfflineQrPayload(e.to_string()))?;

    Ok(ShareBundleV1::single(doc, None, shared_by, 0))
}

// ============================================================================
// LECTURA DE ENLACES `https://host/s/{id}#{clave}`
// ============================================================================

/// Partes de un enlace de receta compartida.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedShareLink {
    /// Origen del servidor, sin barra final (`https://cocinametu.es`).
    pub origin: String,
    pub share_id: String,
    /// Clave del fragmento en `base64url`, sin `#`.
    pub fragment_key_b64: String,
}

fn is_base64url_text(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Separa un enlace pegado por el usuario en origen, identificador y clave.
///
/// Acepta `http(s)://host[:puerto]/s/{id}#{clave}`, con o sin parámetros `?…` antes del `#`. Devuelve
/// `None` si el texto no tiene esa forma; no comprueba que el enlace exista ni que la clave sea válida.
pub fn parse_share_link(text: &str) -> Option<ParsedShareLink> {
    let (before_fragment, fragment) = text.trim().split_once('#')?;
    let without_query = before_fragment
        .split_once('?')
        .map_or(before_fragment, |(path, _)| path);
    let (origin, share_id) = without_query.trim_end_matches('/').rsplit_once("/s/")?;

    let host = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    if host.is_empty() || host.contains(['/', '@', ' ']) {
        return None;
    }
    if share_id.len() > 64 || !is_base64url_text(share_id) || !is_base64url_text(fragment) {
        return None;
    }

    Some(ParsedShareLink {
        origin: origin.to_string(),
        share_id: share_id.to_string(),
        fragment_key_b64: fragment.to_string(),
    })
}

// ============================================================================
// PORTADAS Y VISTA DE PAQUETE PARA LA INTERFAZ (data URL <-> bytes)
// ============================================================================

/// Tipo MIME de una portada según la firma de sus primeros bytes.
///
/// Solo se aceptan WebP y JPEG: son los dos formatos que produce la reducción de fotos en el cliente
/// (WebP donde el motor web sabe codificarlo, JPEG en WebKit) y ninguno de los dos puede llevar código.
pub fn cover_image_mime_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else {
        None
    }
}

/// Convierte la portada que entrega la interfaz (`data:image/...;base64,...`) en los bytes que viajan
/// en el paquete. Rechaza lo que no sea WebP o JPEG y lo que supere `MAX_COVER_WEBP_BYTES`.
pub fn cover_bytes_from_data_url(data_url: &str) -> Result<Vec<u8>, CryptoError> {
    let (header, payload) = data_url
        .trim()
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(','))
        .ok_or_else(|| CryptoError::InvalidCoverImage("no es una data URL".to_string()))?;
    if !header.ends_with(";base64") {
        return Err(CryptoError::InvalidCoverImage(
            "la data URL no está en base64".to_string(),
        ));
    }
    // Límite antes de decodificar: base64 ocupa 4 caracteres por cada 3 bytes.
    if payload.len() > MAX_COVER_WEBP_BYTES.div_ceil(3) * 4 {
        return Err(CryptoError::InvalidCoverImage(format!(
            "supera el máximo de {MAX_COVER_WEBP_BYTES} bytes"
        )));
    }
    let bytes = BASE64_STANDARD
        .decode(payload)
        .map_err(|e| CryptoError::InvalidCoverImage(e.to_string()))?;
    if bytes.len() > MAX_COVER_WEBP_BYTES {
        return Err(CryptoError::InvalidCoverImage(format!(
            "supera el máximo de {MAX_COVER_WEBP_BYTES} bytes"
        )));
    }
    if cover_image_mime_type(&bytes).is_none() {
        return Err(CryptoError::InvalidCoverImage(
            "el formato no es WebP ni JPEG".to_string(),
        ));
    }
    Ok(bytes)
}

/// Convierte los bytes de una portada recibida en una data URL que la interfaz puede pintar.
/// Devuelve `None` si los bytes no son WebP ni JPEG: la receta se muestra entonces sin foto.
pub fn cover_data_url_from_bytes(bytes: &[u8]) -> Option<String> {
    let mime = cover_image_mime_type(bytes)?;
    Some(format!(
        "data:{mime};base64,{}",
        BASE64_STANDARD.encode(bytes)
    ))
}

/// Receta de un paquete tal como la maneja la interfaz: la portada va como data URL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedRecipeView {
    pub doc: RecipeDocV1,
    #[serde(default)]
    pub cover_data_url: Option<String>,
}

/// Paquete de recetas (`ShareBundleV1`) tal como lo maneja la interfaz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedPackView {
    #[serde(default)]
    pub bundle_title: Option<String>,
    #[serde(default)]
    pub shared_by: Option<String>,
    #[serde(default)]
    pub exported_at: i64,
    pub recipes: Vec<SharedRecipeView>,
}

impl SharedPackView {
    /// Vista de un paquete ya validado. Las portadas con formato desconocido se omiten.
    pub fn from_bundle(bundle: &ShareBundleV1) -> Self {
        Self {
            bundle_title: bundle.bundle_title.clone(),
            shared_by: bundle.shared_by.clone(),
            exported_at: bundle.exported_at,
            recipes: bundle
                .recipes
                .iter()
                .map(|entry| SharedRecipeView {
                    doc: entry.doc.clone(),
                    cover_data_url: entry
                        .cover_webp
                        .as_deref()
                        .and_then(cover_data_url_from_bytes),
                })
                .collect(),
        }
    }

    /// Construye el paquete que se envía. Falla si alguna portada no es válida o el paquete no valida.
    pub fn into_bundle(self) -> Result<ShareBundleV1, CryptoError> {
        let mut entries = Vec::with_capacity(self.recipes.len());
        for recipe in self.recipes {
            let cover_webp = recipe
                .cover_data_url
                .as_deref()
                .map(cover_bytes_from_data_url)
                .transpose()?;
            entries.push(SharedRecipeEntry {
                doc: recipe.doc,
                cover_webp,
            });
        }
        let bundle =
            ShareBundleV1::pack(self.bundle_title, self.shared_by, entries, self.exported_at);
        bundle
            .validate()
            .map_err(|e| CryptoError::Serialization(e.to_string()))?;
        Ok(bundle)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{compress_zstd_pure_rust, seal_recipe_bundle};

    /// Con fotos del tamaño máximo, más de 41 recetas ya pasan de 32 MiB de JSON.
    #[test]
    fn cocina_file_with_many_large_photos_opens_again() {
        let photo = vec![0xFF_u8; recetario_domain::MAX_COVER_WEBP_BYTES];
        let bundle = ShareBundleV1::pack(
            Some("Copia de mis recetas".to_string()),
            None,
            (0..45)
                .map(|_| recetario_domain::SharedRecipeEntry {
                    doc: realistic_recipe(3, 2),
                    cover_webp: Some(photo.clone()),
                })
                .collect(),
            1,
        );
        let fast = Argon2BackupParams::interactive_fast();
        let file = export_cocina_bundle(&bundle, None, fast).expect("export");
        let reopened = import_cocina_bundle(&file, None).expect("import");
        assert_eq!(reopened.recipes.len(), 45);
        assert!(reopened == bundle);

        assert!(matches!(
            export_cocina_bundle_with_limit(&bundle, None, fast, 32 * 1024 * 1024),
            Err(CryptoError::CocinaFileTooLarge { .. })
        ));
    }

    pub(crate) fn realistic_recipe(n_ing: usize, n_steps: usize) -> RecipeDocV1 {
        let ings = [
            (
                "500 g de carne picada mixta de ternera y cerdo",
                "carne_picada_mixta",
                500.0,
                "g",
                500.0,
            ),
            (
                "1 cebolla grande picada muy fina",
                "cebolla",
                1.0,
                "unidad",
                180.0,
            ),
            ("2 dientes de ajo", "ajo", 2.0, "diente", 10.0),
            ("1 huevo campero", "huevo", 1.0, "unidad", 60.0),
            ("40 g de pan rallado", "pan_rallado", 40.0, "g", 40.0),
            (
                "3 cucharadas de aceite de oliva virgen extra",
                "aceite_oliva_virgen_extra",
                3.0,
                "cucharada",
                41.0,
            ),
            (
                "400 g de tomate triturado",
                "tomate_triturado",
                400.0,
                "g",
                400.0,
            ),
            (
                "1 vaso de vino blanco seco",
                "vino_blanco",
                1.0,
                "vaso",
                200.0,
            ),
            ("1 hoja de laurel", "laurel", 1.0, "unidad", 0.5),
            (
                "1 cucharadita de pimentón dulce de la Vera",
                "pimenton_dulce",
                1.0,
                "cucharadita",
                3.0,
            ),
            (
                "Sal y pimienta negra recién molida al gusto",
                "sal",
                1.0,
                "pizca",
                2.0,
            ),
            (
                "Perejil fresco picado para servir",
                "perejil",
                1.0,
                "ramita",
                4.0,
            ),
        ];
        let steps = [
            "Mezclar la carne picada con el huevo, el pan rallado, un ajo picado, sal y pimienta hasta obtener una masa homogénea.",
            "Formar albóndigas del tamaño de una nuez, pasarlas por harina y dorarlas en una sartén con el aceite bien caliente.",
            "En el mismo aceite, pochar la cebolla y el otro ajo a fuego lento durante diez minutos sin que lleguen a tomar color.",
            "Añadir el pimentón fuera del fuego, remover, incorporar el vino blanco y dejar que evapore el alcohol un par de minutos.",
            "Agregar el tomate triturado y el laurel, salpimentar y cocer la salsa a fuego suave durante quince minutos.",
            "Incorporar las albóndigas a la salsa, tapar y cocinar veinte minutos más. Servir con perejil picado y patatas fritas.",
            "Dejar reposar cinco minutos antes de llevar a la mesa para que la salsa espese y se asienten los sabores.",
            "Si sobra, guardar en un táper de cristal en la nevera hasta tres días o congelar por raciones individuales.",
        ];
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Albóndigas en salsa de tomate de la abuela Carmen".to_string(),
            author_note: Some("El secreto es dorarlas bien antes de meterlas en la salsa y no tener prisa con el sofrito.".to_string()),
            servings_base: 4,
            prep_minutes: 25,
            cook_minutes: 50,
            difficulty: Difficulty::Medium,
            category: DishCategory::Main,
            flavors: FlavorProfile { sweet: 1, salty: 3, sour: 2, bitter: 0, umami: 4, spicy: 1 },
            ingredients: ings.iter().take(n_ing).map(|(t, f, q, u, g)| IngredientItem {
                id: new_uuid_v7(),
                display_text: (*t).to_string(),
                canonical_food_id: Some((*f).to_string()),
                quantity_value: Some(*q),
                quantity_unit: Some((*u).to_string()),
                normalized_grams: Some(*g),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }).collect(),
            steps: steps.iter().take(n_steps).enumerate().map(|(i, s)| StepItem {
                step_number: u16::try_from(i + 1).expect("step number"),
                instruction: (*s).to_string(),
                timer_seconds: Some(600),
                temperature_celsius: None,
            }).collect(),
        }
    }

    fn recipe(title: &str, steps: usize) -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: recetario_domain::new_uuid_v7(),
            title: title.to_string(),
            author_note: Some("El sofrito, muy despacio".to_string()),
            servings_base: 4,
            prep_minutes: 20,
            cook_minutes: 45,
            difficulty: Difficulty::Medium,
            category: DishCategory::Main,
            flavors: FlavorProfile {
                sweet: 1,
                salty: 3,
                sour: 1,
                bitter: 0,
                umami: 4,
                spicy: 1,
            },
            ingredients: vec![
                IngredientItem {
                    id: recetario_domain::new_uuid_v7(),
                    display_text: "400 g de lentejas pardinas".to_string(),
                    canonical_food_id: Some("lenteja_pardina".to_string()),
                    quantity_value: Some(400.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(400.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: recetario_domain::new_uuid_v7(),
                    display_text: "1 cucharadita de pimentón dulce de la Vera".to_string(),
                    canonical_food_id: Some("pimenton_dulce".to_string()),
                    quantity_value: Some(1.0),
                    quantity_unit: Some("cucharadita".to_string()),
                    normalized_grams: Some(3.0),
                    scaling_mode: ScalingMode::SublinearSpice,
                    optional: false,
                },
            ],
            steps: (1..=steps)
                .map(|n| StepItem {
                    step_number: u16::try_from(n).expect("step number"),
                    instruction: format!(
                        "Paso {n}: rehogar la verdura picada, añadir las lentejas y cubrir con agua fría."
                    ),
                    timer_seconds: Some(600),
                    temperature_celsius: None,
                })
                .collect(),
        }
    }

    fn pack_of_three() -> ShareBundleV1 {
        let fake_webp = |seed: u8| -> Vec<u8> {
            let mut bytes = b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec();
            bytes.extend((0..2_048_u32).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)));
            bytes
        };
        ShareBundleV1::pack(
            Some("Tápers rápidos para la uni".to_string()),
            Some("Mamá".to_string()),
            vec![
                SharedRecipeEntry {
                    doc: recipe("Lentejas estofadas de la abuela", 3),
                    cover_webp: Some(fake_webp(1)),
                },
                SharedRecipeEntry {
                    doc: recipe("Tortilla de patatas jugosa", 2),
                    cover_webp: None,
                },
                SharedRecipeEntry {
                    doc: recipe("Arroz al horno", 4),
                    cover_webp: Some(fake_webp(7)),
                },
            ],
            1_798_700_000,
        )
    }

    #[test]
    fn cocina_file_roundtrips_a_pack_of_three_recipes_plain_and_with_passphrase() {
        let bundle = pack_of_three();
        let fast = Argon2BackupParams::interactive_fast();

        // Sin contraseña: cabecera COCINA01 y contenido legible con zstd estándar.
        let plain = export_cocina_bundle(&bundle, None, fast).expect("export plain");
        assert_eq!(&plain[..8], COCINA_PLAIN_MAGIC);
        assert!(!is_cocina_bundle_encrypted(&plain));
        let inner = decompress_zstd_bounded(&plain[8..], MAX_DECOMPRESSED_COCINA_BYTES)
            .expect("zstd estándar");
        assert!(inner.starts_with(b"{\"bundle_version\":1"));
        let reopened = import_cocina_bundle(&plain, None).expect("import plain");
        assert_eq!(reopened, bundle);
        assert_eq!(reopened.recipes.len(), 3);
        assert_eq!(reopened.shared_by.as_deref(), Some("Mamá"));

        // Una contraseña vacía o de solo espacios equivale a no poner contraseña.
        let blank_pass = export_cocina_bundle(&bundle, Some("   "), fast).expect("export blank");
        assert_eq!(&blank_pass[..8], COCINA_PLAIN_MAGIC);

        // Con contraseña: cabecera COCINAE1, sin texto legible, y exige la contraseña correcta.
        let sealed =
            export_cocina_bundle(&bundle, Some("cuchara-de-palo"), fast).expect("export enc");
        assert_eq!(&sealed[..8], COCINA_ENCRYPTED_MAGIC);
        assert!(is_cocina_bundle_encrypted(&sealed));
        assert!(!sealed.windows(8).any(|w| w == b"Lentejas"));
        assert_eq!(
            import_cocina_bundle(&sealed, None),
            Err(CryptoError::CocinaPassphraseRequired)
        );
        assert_eq!(
            import_cocina_bundle(&sealed, Some("  ")),
            Err(CryptoError::CocinaPassphraseRequired)
        );
        assert!(import_cocina_bundle(&sealed, Some("otra-clave")).is_err());
        assert_eq!(
            import_cocina_bundle(&sealed, Some("cuchara-de-palo")).expect("import enc"),
            bundle
        );
    }

    #[test]
    fn decrypt_cocina_payload_returns_zeroizing_buffer() {
        let bundle = pack_of_three();
        let fast = Argon2BackupParams::interactive_fast();

        for passphrase in [None, Some("cuchara-de-palo")] {
            let file = export_cocina_bundle(&bundle, passphrase, fast).expect("export");
            // La anotación de tipo hace que el test deje de compilar si la función devuelve otra cosa.
            let payload: Zeroizing<Vec<u8>> =
                decrypt_cocina_payload(&file, passphrase).expect("payload");
            let inner =
                decompress_zstd_bounded(&payload, MAX_DECOMPRESSED_COCINA_BYTES).expect("zstd");
            assert!(inner.starts_with(b"{\"bundle_version\":1"));
        }
    }

    #[test]
    fn cocina_import_with_invalid_json_returns_error() {
        // `.cocina` cifrado cuyo contenido, una vez descifrado y descomprimido, no es JSON.
        let compressed = compress_zstd(b"esto no es un paquete de recetas").expect("zstd");
        let encrypted = encrypt_backup_with_passphrase(
            &compressed,
            "cuchara-de-palo",
            Argon2BackupParams::interactive_fast(),
        )
        .expect("encrypt");
        let mut file = COCINA_ENCRYPTED_MAGIC.to_vec();
        file.extend_from_slice(&encrypted);

        assert!(matches!(
            import_cocina_bundle(&file, Some("cuchara-de-palo")),
            Err(CryptoError::Serialization(_))
        ));
    }

    #[test]
    fn cocina_import_reports_unsupported_params() {
        // Archivo `.cocina` de 100 bytes cuya cabecera pide 512 MiB de memoria a Argon2id.
        let mut file = COCINA_ENCRYPTED_MAGIC.to_vec();
        file.extend_from_slice(b"CMTBAK01");
        file.extend_from_slice(&524_288_u32.to_le_bytes()); // memoria en KiB
        file.extend_from_slice(&1_u32.to_le_bytes()); // iteraciones
        file.extend_from_slice(&1_u32.to_le_bytes()); // hilos
        file.extend_from_slice(&[7_u8; 16]); // sal
        file.extend_from_slice(&[9_u8; 24]); // nonce
        file.extend_from_slice(&[0_u8; 32]); // relleno
        assert_eq!(file.len(), 100);

        assert_eq!(
            import_cocina_bundle(&file, Some("x")).map(|_| ()),
            Err(CryptoError::UnsupportedBackupParams {
                m_cost_kib: 524_288,
                t_cost_iterations: 1,
                p_cost_lanes: 1,
            })
        );
    }

    #[test]
    fn cocina_import_rejects_unknown_headers_truncated_and_invalid_bundles() {
        assert_eq!(
            import_cocina_bundle(b"COCINA01", None),
            Err(CryptoError::InvalidCocinaHeader)
        );
        assert_eq!(
            import_cocina_bundle(b"PK\x03\x04 esto es un zip, no un .cocina", None),
            Err(CryptoError::InvalidCocinaHeader)
        );

        let mut corrupted = export_cocina_bundle(
            &pack_of_three(),
            None,
            Argon2BackupParams::interactive_fast(),
        )
        .expect("export");
        let last = corrupted.len() - 1;
        corrupted.truncate(last / 2);
        assert!(import_cocina_bundle(&corrupted, None).is_err());

        // Un paquete bien formado pero con una receta inválida no se acepta.
        let mut invalid = pack_of_three();
        invalid.recipes[1].doc.title = String::new();
        let mut raw = COCINA_PLAIN_MAGIC.to_vec();
        raw.extend(compress_zstd(&serde_json::to_vec(&invalid).expect("json")).expect("zstd"));
        assert!(matches!(
            import_cocina_bundle(&raw, None),
            Err(CryptoError::Serialization(_))
        ));
        assert!(
            export_cocina_bundle(&invalid, None, Argon2BackupParams::interactive_fast()).is_err()
        );
    }

    #[test]
    fn offline_qr_roundtrips_one_recipe_within_the_1200_byte_limit() {
        let doc = recipe("Lentejas estofadas de la abuela", 3);
        let encoded = encode_offline_recipe_qr(&doc, Some("  Abuela Lola ")).expect("encode qr");

        assert!(encoded.payload.starts_with(OFFLINE_QR_PREFIX));
        assert_eq!(encoded.byte_length, encoded.payload.len());
        assert!(
            encoded.byte_length <= MAX_OFFLINE_QR_BYTES,
            "payload de {} bytes",
            encoded.byte_length
        );
        assert!(encoded.view_box_size > 0);
        assert!(encoded.path_d.starts_with('M'));

        let decoded =
            decode_offline_recipe_qr(&format!("  {}\n", encoded.payload)).expect("decode");
        assert_eq!(decoded.bundle_version, SHARE_BUNDLE_VERSION_V1);
        assert_eq!(decoded.recipes.len(), 1);
        // El QR no transporta identificadores: llegan nuevos y el contenido es el mismo.
        let received = &decoded.recipes[0].doc;
        assert_ne!(received.id, doc.id);
        assert!(received.has_same_content_ignoring_ids(&doc));
        assert!(received.validate().is_ok());
        assert_eq!(decoded.recipes[0].cover_webp, None);
        assert_eq!(decoded.shared_by.as_deref(), Some("Abuela Lola"));

        // Sin atribución el campo no viaja en el QR.
        let anonymous = encode_offline_recipe_qr(&doc, None).expect("encode anonymous");
        assert!(anonymous.byte_length < encoded.byte_length);
        assert_eq!(
            decode_offline_recipe_qr(&anonymous.payload)
                .expect("decode")
                .shared_by,
            None
        );
    }

    #[test]
    fn offline_qr_fits_realistic_home_recipes_and_keeps_every_field() {
        // Receta casera con texto real en español: 10 ingredientes y 6 pasos deben caber.
        for (ingredients, steps) in [(6, 4), (8, 5), (10, 6)] {
            let doc = realistic_recipe(ingredients, steps);
            let encoded =
                encode_offline_recipe_qr(&doc, Some("Abuela Carmen")).unwrap_or_else(|e| {
                    panic!("{ingredients} ingredientes y {steps} pasos deberían caber: {e}")
                });
            assert!(encoded.byte_length <= MAX_OFFLINE_QR_BYTES);
            let decoded = decode_offline_recipe_qr(&encoded.payload).expect("decode");
            assert!(decoded.recipes[0].doc.has_same_content_ignoring_ids(&doc));
        }

        // Todos los campos que no son identificadores sobreviven, también los menos habituales.
        let mut doc = realistic_recipe(3, 2);
        doc.difficulty = Difficulty::Hard;
        doc.category = DishCategory::Dessert;
        doc.author_note = None;
        doc.ingredients[0].scaling_mode = ScalingMode::Leavening;
        doc.ingredients[1].scaling_mode = ScalingMode::FixedFrying;
        doc.ingredients[1].optional = true;
        doc.ingredients[2].canonical_food_id = None;
        doc.ingredients[2].quantity_value = None;
        doc.ingredients[2].quantity_unit = None;
        doc.ingredients[2].normalized_grams = Some(12.5);
        doc.steps[0].timer_seconds = None;
        doc.steps[1].temperature_celsius = Some(180);
        let encoded = encode_offline_recipe_qr(&doc, None).expect("encode");
        let decoded = decode_offline_recipe_qr(&encoded.payload).expect("decode");
        assert!(decoded.recipes[0].doc.has_same_content_ignoring_ids(&doc));
        assert_eq!(decoded.recipes[0].doc.steps[1].step_number, 2);
    }

    #[test]
    fn offline_qr_decodes_payloads_compressed_by_the_browser_encoder() {
        // El navegador (wasm32) comprime con el codificador en Rust puro: el móvil debe poder leerlo.
        let doc = recipe("Tortilla de patatas jugosa", 2);
        let wire_json = encode_offline_qr_wire(&doc, Some("Web")).expect("wire");
        let compressed = compress_zstd_pure_rust(&wire_json);
        let payload = format!("{OFFLINE_QR_PREFIX}{}", encode_base64url(&compressed));
        assert!(
            payload.len() <= MAX_OFFLINE_QR_BYTES,
            "payload de {} bytes",
            payload.len()
        );

        let decoded = decode_offline_recipe_qr(&payload).expect("decode");
        assert!(decoded.recipes[0].doc.has_same_content_ignoring_ids(&doc));
        assert_eq!(decoded.shared_by.as_deref(), Some("Web"));
    }

    #[test]
    fn offline_qr_rejects_total_minutes_overflow() {
        let mut too_long = recipe("Fabada de la tía", 2);
        too_long.prep_minutes = 40_000;
        too_long.cook_minutes = 40_000;

        // El codificador no genera un QR para una receta que no pasa la validación.
        assert!(matches!(
            encode_offline_recipe_qr(&too_long, Some("Tía")),
            Err(CryptoError::Serialization(_))
        ));

        // Un QR construido sin pasar por el codificador se rechaza al leerlo.
        let wire_json = encode_offline_qr_wire(&too_long, Some("Tía")).expect("wire json");
        let compressed = compress_zstd_with_level(&wire_json, OFFLINE_QR_ZSTD_LEVEL).expect("zstd");
        let payload = format!("{OFFLINE_QR_PREFIX}{}", encode_base64url(&compressed));
        match decode_offline_recipe_qr(&payload) {
            Err(CryptoError::InvalidOfflineQrPayload(detail)) => {
                assert!(detail.contains("65535"), "detalle inesperado: {detail}");
            }
            other => panic!("se esperaba un error de validación, se obtuvo {other:?}"),
        }
    }

    #[test]
    fn offline_qr_rejects_recipes_that_do_not_fit_and_malformed_payloads() {
        // Los pasos llevan texto distinto entre sí para que la compresión no los reduzca a nada.
        let mut long_doc = recipe("Cocido completo de tres vuelcos", 1);
        long_doc.steps = (1..=60_u16)
            .map(|n| StepItem {
                step_number: n,
                instruction: (0..40_u32)
                    .map(|i| format!("{:x}", (u32::from(n) * 7_919 + i * 104_729) % 65_521))
                    .collect::<Vec<_>>()
                    .join(" "),
                timer_seconds: None,
                temperature_celsius: None,
            })
            .collect();
        match encode_offline_recipe_qr(&long_doc, None) {
            Err(CryptoError::OfflineQrTooLarge { actual, max_bytes }) => {
                assert!(actual > MAX_OFFLINE_QR_BYTES);
                assert_eq!(max_bytes, MAX_OFFLINE_QR_BYTES);
            }
            other => panic!("se esperaba OfflineQrTooLarge, recibido {other:?}"),
        }

        assert!(matches!(
            decode_offline_recipe_qr("cocinametu://pair?s=abc&h=def"),
            Err(CryptoError::InvalidOfflineQrPayload(_))
        ));
        assert!(decode_offline_recipe_qr("COCINA1:###no-es-base64###").is_err());
        assert!(decode_offline_recipe_qr("COCINA1:aGVsbG8gd29ybGQ").is_err());

        // Trama zstd válida pero con una receta que no cumple los invariantes.
        let mut invalid = recipe("Sin pasos", 1);
        invalid.steps.clear();
        let qr_payload = |wire_json: &[u8]| {
            format!(
                "{OFFLINE_QR_PREFIX}{}",
                encode_base64url(&compress_zstd(wire_json).expect("zstd"))
            )
        };
        let no_steps = qr_payload(&encode_offline_qr_wire(&invalid, None).expect("wire"));
        assert!(matches!(
            decode_offline_recipe_qr(&no_steps),
            Err(CryptoError::InvalidOfflineQrPayload(_))
        ));

        // Versión de formato o códigos de enumeración desconocidos.
        let valid_wire = String::from_utf8(
            encode_offline_qr_wire(&recipe("Flan de huevo", 1), None).expect("wire"),
        )
        .expect("utf8");
        assert!(valid_wire.starts_with("[1,\"Flan de huevo\""));
        let future_version = valid_wire.replacen("[1,", "[2,", 1);
        assert!(matches!(
            decode_offline_recipe_qr(&qr_payload(future_version.as_bytes())),
            Err(CryptoError::InvalidOfflineQrPayload(_))
        ));
        let unknown_category = valid_wire.replacen(",20,45,1,1,", ",20,45,1,9,", 1);
        assert_ne!(unknown_category, valid_wire);
        assert!(matches!(
            decode_offline_recipe_qr(&qr_payload(unknown_category.as_bytes())),
            Err(CryptoError::InvalidOfflineQrPayload(_))
        ));
    }

    #[test]
    fn web_link_bundle_seals_opens_and_exposes_only_the_hash_of_the_delete_secret() {
        let bundle = pack_of_three();
        let sealed = seal_share_bundle_v1(&bundle).expect("seal");

        assert!(!sealed.opaque_blob.windows(8).any(|w| w == b"Lentejas"));
        let delete_secret = decode_base64url(sealed.delete_secret_b64.as_str()).expect("secret");
        assert_eq!(delete_secret.len(), 32);
        assert_eq!(
            sealed.delete_token_hash_b64,
            encode_base64url(&blake3_256(&delete_secret))
        );
        assert_ne!(
            sealed.delete_token_hash_b64,
            sealed.delete_secret_b64.as_str()
        );

        let opened =
            open_share_bundle_v1(&sealed.opaque_blob, &sealed.fragment_key_b64).expect("open");
        assert_eq!(opened, bundle);

        let other = seal_share_bundle_v1(&bundle).expect("seal again");
        assert_ne!(other.fragment_key_b64, sealed.fragment_key_b64);
        assert_ne!(
            other.delete_secret_b64.as_str(),
            sealed.delete_secret_b64.as_str()
        );
        assert!(open_share_bundle_v1(&sealed.opaque_blob, &other.fragment_key_b64).is_err());

        let mut empty = bundle.clone();
        empty.recipes.clear();
        assert!(seal_share_bundle_v1(&empty).is_err());
    }

    #[test]
    fn web_link_opens_legacy_single_recipe_bundles_from_before_phase_7() {
        let doc = recipe("Arroz al horno", 2);
        let legacy = SharedRecipeBundle {
            recipe: doc.clone(),
            cover_webp: Some(vec![1, 2, 3, 4]),
        };
        let (blob, key) = seal_recipe_bundle(&legacy).expect("seal legacy");

        let opened = open_share_bundle_v1(&blob, &key).expect("open legacy");
        assert_eq!(opened.bundle_version, SHARE_BUNDLE_VERSION_V1);
        assert_eq!(opened.bundle_title, None);
        assert_eq!(opened.shared_by, None);
        assert_eq!(opened.recipes.len(), 1);
        assert_eq!(opened.recipes[0].doc, doc);
        assert_eq!(
            opened.recipes[0].cover_webp.as_deref(),
            Some(&[1_u8, 2, 3, 4][..])
        );
    }

    fn fake_webp(len: usize) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        bytes.resize(len.max(16), 0x5A);
        bytes
    }

    #[test]
    fn cover_photos_convert_between_data_url_and_bytes_and_reject_other_formats() {
        let webp = fake_webp(2_000);
        let webp_url = cover_data_url_from_bytes(&webp).expect("webp data url");
        assert!(webp_url.starts_with("data:image/webp;base64,"));
        assert_eq!(cover_bytes_from_data_url(&webp_url).expect("back"), webp);

        let jpeg = [vec![0xFF, 0xD8, 0xFF, 0xE0], vec![7_u8; 500]].concat();
        let jpeg_url = cover_data_url_from_bytes(&jpeg).expect("jpeg data url");
        assert!(jpeg_url.starts_with("data:image/jpeg;base64,"));
        // El tipo declarado en la data URL no se usa: decide la firma de los bytes.
        let mislabeled = jpeg_url.replacen("image/jpeg", "image/svg+xml", 1);
        assert_eq!(cover_bytes_from_data_url(&mislabeled).expect("jpeg"), jpeg);

        let svg =
            BASE64_STANDARD.encode(b"<svg xmlns='http://www.w3.org/2000/svg'><script/></svg>");
        assert!(matches!(
            cover_bytes_from_data_url(&format!("data:image/svg+xml;base64,{svg}")),
            Err(CryptoError::InvalidCoverImage(_))
        ));
        assert_eq!(cover_data_url_from_bytes(b"<svg></svg>"), None);
        assert!(cover_bytes_from_data_url("https://example.org/foto.webp").is_err());
        assert!(cover_bytes_from_data_url("data:image/webp,sin-base64").is_err());

        let too_big = cover_data_url_from_bytes(&fake_webp(MAX_COVER_WEBP_BYTES + 1)).expect("url");
        assert!(matches!(
            cover_bytes_from_data_url(&too_big),
            Err(CryptoError::InvalidCoverImage(_))
        ));
        let at_limit = cover_data_url_from_bytes(&fake_webp(MAX_COVER_WEBP_BYTES)).expect("url");
        assert_eq!(
            cover_bytes_from_data_url(&at_limit).expect("limit").len(),
            MAX_COVER_WEBP_BYTES
        );
    }

    #[test]
    fn pack_view_round_trips_through_bundle_and_drops_unknown_cover_formats_on_read() {
        let view = SharedPackView {
            bundle_title: Some("  Navidad en casa ".to_string()),
            shared_by: Some("Abuela Carmen".to_string()),
            exported_at: 1_800_000_000,
            recipes: vec![
                SharedRecipeView {
                    doc: recipe("Sopa de galets", 3),
                    cover_data_url: cover_data_url_from_bytes(&fake_webp(900)),
                },
                SharedRecipeView {
                    doc: recipe("Turrón de yema", 2),
                    cover_data_url: None,
                },
            ],
        };
        let bundle = view.clone().into_bundle().expect("bundle");
        assert_eq!(bundle.bundle_title.as_deref(), Some("Navidad en casa"));
        assert_eq!(
            bundle.recipes[0].cover_webp.as_ref().map(Vec::len),
            Some(900)
        );
        assert_eq!(bundle.recipes[1].cover_webp, None);

        let back = SharedPackView::from_bundle(&bundle);
        assert_eq!(back.recipes, view.recipes);
        assert_eq!(back.shared_by, view.shared_by);

        // Un paquete recibido con bytes que no son una imagen aceptada se lee sin foto.
        let mut odd = bundle.clone();
        odd.recipes[0].cover_webp = Some(vec![1, 2, 3, 4]);
        assert_eq!(
            SharedPackView::from_bundle(&odd).recipes[0].cover_data_url,
            None
        );

        let mut bad = view;
        bad.recipes[1].cover_data_url = Some("data:text/html;base64,PGI+".to_string());
        assert!(matches!(
            bad.into_bundle(),
            Err(CryptoError::InvalidCoverImage(_))
        ));
    }

    #[test]
    fn share_links_are_split_into_origin_id_and_key_and_other_text_is_rejected() {
        let parsed = parse_share_link(
            "  https://cocinametu.es/s/7d8b0c1e2f3a4b5c6d7e8f9a0b1c2d3e#Q2xhdmVfZGVfMzJfYnl0ZXM \n",
        )
        .expect("link");
        assert_eq!(parsed.origin, "https://cocinametu.es");
        assert_eq!(parsed.share_id, "7d8b0c1e2f3a4b5c6d7e8f9a0b1c2d3e");
        assert_eq!(parsed.fragment_key_b64, "Q2xhdmVfZGVfMzJfYnl0ZXM");

        let local =
            parse_share_link("http://127.0.0.1:8787/s/abc123/?utm=x#clave-1_2").expect("local");
        assert_eq!(local.origin, "http://127.0.0.1:8787");
        assert_eq!(local.share_id, "abc123");
        assert_eq!(local.fragment_key_b64, "clave-1_2");

        for rejected in [
            "",
            "hola",
            "COCINA1:AAAA",
            "https://cocinametu.es/s/abc123",
            "https://cocinametu.es/s/abc123#",
            "https://cocinametu.es/s/#clave",
            "https://cocinametu.es/m/buzon#clave",
            "ftp://cocinametu.es/s/abc123#clave",
            "https://usuario@cocinametu.es/s/abc123#clave",
            "https://cocinametu.es/otra/ruta/s/abc123#clave",
            "https://cocinametu.es/s/abc 123#clave",
            "https://cocinametu.es/s/abc123#cla ve",
            "https:///s/abc123#clave",
        ] {
            assert_eq!(parse_share_link(rejected), None, "{rejected}");
        }
    }
}
