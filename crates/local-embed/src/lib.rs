#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

#[cfg(feature = "candle")]
use candle_core::{DType, Device, Tensor};
#[cfg(feature = "candle")]
use candle_nn::VarBuilder;
#[cfg(feature = "candle")]
use candle_transformers::models::bert::{BertModel, Config as BertConfig, DTYPE};
use recetario_domain::{normalize_search_text, DishCategory, RecipeDocV1};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
#[cfg(feature = "candle")]
use tokenizers::{Tokenizer, TruncationParams};

/// Dimensión universal Matryoshka (`FLOAT[256]`) exigida por `SPEC.md` §2, §4 y §6.3.
pub const EMBEDDING_DIM: usize = 256;
const FEATURE_HASH_DIM: usize = 512;
#[cfg(feature = "candle")]
const MAX_TOKEN_SEQ_LEN: usize = 256;

pub type EmbeddingVec = [f32; EMBEDDING_DIM];

/// Errores tipados y serializables del motor de embeddings local.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum EmbedError {
    #[error("error de E/S cargando modelo local: {0}")]
    Io(String),

    #[error("error de configuración o manifiesto JSON: {0}")]
    Json(String),

    #[error("fallo de integridad SHA-256 en '{file}': esperado {expected}, recibido {actual}")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    #[error("archivo requerido ausente en directorio del modelo: '{0}'")]
    MissingModelFile(String),

    #[error("error del tokenizador local: {0}")]
    Tokenizer(String),

    #[error("error de inferencia tensorial Candle: {0}")]
    Candle(String),

    #[error("perfil de modelo '{0}' no encontrado en manifest.json")]
    UnknownProfile(String),
}

impl From<std::io::Error> for EmbedError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<serde_json::Error> for EmbedError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err.to_string())
    }
}

#[cfg(feature = "candle")]
impl From<candle_core::Error> for EmbedError {
    fn from(err: candle_core::Error) -> Self {
        Self::Candle(err.to_string())
    }
}

/// Manifiesto de perfiles de modelos locales (`assets/models/manifest.json`) con hashes SHA-256 fijados.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManifest {
    pub default_profile: String,
    pub embedding_dim: usize,
    pub profiles: BTreeMap<String, ModelProfileSpec>,
}

/// Especificación y hashes SHA-256 de un perfil de modelo BERT/MiniLM/E5 en `assets/models/<profile>/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelProfileSpec {
    pub repo_id: String,
    #[serde(default)]
    pub use_e5_prefix: bool,
    #[serde(default)]
    pub approx_size_mb: u32,
    pub files: BTreeMap<String, String>,
}

impl ModelManifest {
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, EmbedError> {
        let content = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&content)?)
    }
}

/// Calcula el hash SHA-256 hexadecimal en minúsculas de un archivo en disco en bloques de 64 KiB.
pub fn compute_file_sha256(path: impl AsRef<Path>) -> Result<String, EmbedError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 65_536];
    loop {
        let read_bytes = file.read(&mut buf)?;
        if read_bytes == 0 {
            break;
        }
        hasher.update(&buf[..read_bytes]);
    }
    let digest = hasher.finalize();
    Ok(encode_hex_lower(&digest))
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}

/// Verifica que todos los archivos declarados en `profile` existan en `model_dir` y coincidan con su SHA-256.
pub fn verify_model_directory(
    model_dir: impl AsRef<Path>,
    profile: &ModelProfileSpec,
) -> Result<(), EmbedError> {
    let base = model_dir.as_ref();
    for (rel_file, expected_sha) in &profile.files {
        let full_path = base.join(rel_file);
        if !full_path.exists() {
            return Err(EmbedError::MissingModelFile(
                full_path.display().to_string(),
            ));
        }
        let actual_sha = compute_file_sha256(&full_path)?;
        if !actual_sha.eq_ignore_ascii_case(expected_sha.trim()) {
            return Err(EmbedError::ChecksumMismatch {
                file: rel_file.clone(),
                expected: expected_sha.to_lowercase(),
                actual: actual_sha,
            });
        }
    }
    Ok(())
}

/// Contrato común para motores de embeddings locales de `256` dimensiones normalizadas (`||v||_2 = 1`).
pub trait TextEmbedder {
    /// Genera el vector `FLOAT[256]` normalizado para una consulta de usuario.
    fn embed_query(&self, query: &str) -> Result<EmbeddingVec, EmbedError>;

    /// Genera el vector `FLOAT[256]` normalizado para un pasaje o texto libre.
    fn embed_passage(&self, passage: &str) -> Result<EmbeddingVec, EmbedError>;

    /// Serializa semánticamente una receta `RecipeDocV1` y devuelve su vector `FLOAT[256]`.
    fn embed_recipe(&self, recipe: &RecipeDocV1) -> Result<EmbeddingVec, EmbedError> {
        let passage = format_recipe_for_embedding(recipe);
        self.embed_passage(&passage)
    }
}

/// Motor neuronal real basado en `candle` (`BertModel` sobre `safetensors`) con truncado Matryoshka a 256d.
#[cfg(feature = "candle")]
pub struct CandleBertEmbedder {
    model: BertModel,
    tokenizer: Tokenizer,
    device: Device,
    hidden_size: usize,
    use_e5_prefix: bool,
}

#[cfg(feature = "candle")]
impl CandleBertEmbedder {
    /// Carga un modelo BERT/MiniLM/E5 desde disco (`config.json`, `tokenizer.json`, `model.safetensors`),
    /// verificando previamente sus sumas SHA-256 si se proporciona `profile_spec`.
    pub fn load_from_dir(
        model_dir: impl AsRef<Path>,
        profile_spec: Option<&ModelProfileSpec>,
    ) -> Result<Self, EmbedError> {
        let dir = model_dir.as_ref();
        if let Some(spec) = profile_spec {
            verify_model_directory(dir, spec)?;
        }

        let config_path = dir.join("config.json");
        let tokenizer_path = dir.join("tokenizer.json");
        let weights_path = dir.join("model.safetensors");

        for required in [&config_path, &tokenizer_path, &weights_path] {
            if !required.exists() {
                return Err(EmbedError::MissingModelFile(required.display().to_string()));
            }
        }

        let config_str = fs::read_to_string(&config_path)?;
        let config: BertConfig = serde_json::from_str(&config_str)?;
        let hidden_size = config.hidden_size;

        let mut tokenizer = Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        let _ = tokenizer.with_truncation(Some(TruncationParams {
            max_length: MAX_TOKEN_SEQ_LEN,
            ..TruncationParams::default()
        }));
        tokenizer.with_padding(None);

        let device = Device::Cpu;
        let safetensor_bytes = fs::read(&weights_path)?;
        let vb = VarBuilder::from_buffered_safetensors(safetensor_bytes, DTYPE, &device)?;
        let model = BertModel::load(vb, &config)?;
        let use_e5_prefix = profile_spec.is_some_and(|p| p.use_e5_prefix);

        Ok(Self {
            model,
            tokenizer,
            device,
            hidden_size,
            use_e5_prefix,
        })
    }

    /// Construye una instancia directamente a partir de componentes en memoria (útil para tests unitarios de Candle).
    pub fn from_components(
        model: BertModel,
        mut tokenizer: Tokenizer,
        device: Device,
        hidden_size: usize,
        use_e5_prefix: bool,
    ) -> Self {
        let _ = tokenizer.with_truncation(Some(TruncationParams {
            max_length: MAX_TOKEN_SEQ_LEN,
            ..TruncationParams::default()
        }));
        tokenizer.with_padding(None);
        Self {
            model,
            tokenizer,
            device,
            hidden_size,
            use_e5_prefix,
        }
    }

    fn encode_internal(
        &self,
        text: &str,
        prefix: Option<&str>,
    ) -> Result<EmbeddingVec, EmbedError> {
        let prepared = match prefix {
            Some(p) if self.use_e5_prefix => format!("{p}{}", text.trim()),
            _ => text.trim().to_string(),
        };
        let input_text = if prepared.is_empty() {
            "receta".to_string()
        } else {
            prepared
        };

        let encoding = self
            .tokenizer
            .encode(input_text, true)
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;

        let ids = encoding.get_ids();
        let mask = encoding.get_attention_mask();
        if ids.is_empty() {
            return Ok(canonical_unit_fallback());
        }

        let token_ids = Tensor::new(ids, &self.device)?.unsqueeze(0)?;
        let token_type_ids = token_ids.zeros_like()?;
        let attention_mask = Tensor::new(mask, &self.device)?.unsqueeze(0)?;

        // Inferencia BERT local en CPU: salida [1, seq_len, hidden_size]
        let hidden_states =
            self.model
                .forward(&token_ids, &token_type_ids, Some(&attention_mask))?;

        // Mean pooling ponderado por attention_mask: [1, seq_len, 1]
        let mask_f32 = attention_mask.to_dtype(DType::F32)?.unsqueeze(2)?;
        let masked_hidden = hidden_states.broadcast_mul(&mask_f32)?;
        let summed = masked_hidden.sum(1)?; // [1, hidden_size]
        let token_count = mask_f32.sum(1)?.clamp(1e-9, f64::MAX)?; // [1, 1]
        let pooled = summed.broadcast_div(&token_count)?.squeeze(0)?; // [hidden_size]

        let pooled_vec: Vec<f32> = pooled.to_vec1()?;
        Ok(matryoshka_truncate_and_normalize(
            &pooled_vec,
            self.hidden_size,
        ))
    }
}

#[cfg(feature = "candle")]
impl TextEmbedder for CandleBertEmbedder {
    fn embed_query(&self, query: &str) -> Result<EmbeddingVec, EmbedError> {
        self.encode_internal(query, Some("query: "))
    }

    fn embed_passage(&self, passage: &str) -> Result<EmbeddingVec, EmbedError> {
        self.encode_internal(passage, Some("passage: "))
    }
}

/// Anclas conceptuales culinarias multilingües (ES/EN) para el modo ligero determinista offline,
/// permitiendo recuperar platos por intención semántica (*"algo caliente para un día de lluvia"* -> guisos/sopas)
/// sin necesidad de descargar 35+ MB en entornos CI o tests offline.
const CULINARY_CONCEPT_CLUSTERS: &[&[&str]] = &[
    // 0: Platos reconfortantes, calientes, de cuchara y días lluviosos/invernales
    &[
        "caliente",
        "calentito",
        "calentita",
        "lluvia",
        "lluvioso",
        "invierno",
        "invernal",
        "reconfortante",
        "humeante",
        "guiso",
        "guisar",
        "estofado",
        "estofada",
        "estofadas",
        "potaje",
        "cocido",
        "fabada",
        "fabes",
        "lentejas",
        "alubias",
        "garbanzos",
        "marmitako",
        "fuego lento",
        "cazuela",
        "hervir",
        "cocer",
    ],
    // 1: Platos frescos, ligeros, veraniegos y ensaladas/sopas frías
    &[
        "fresco",
        "fresca",
        "fresquito",
        "verano",
        "calor",
        "ligero",
        "ligera",
        "refrescante",
        "fria",
        "gazpacho",
        "salmorejo",
        "ensalada",
        "pepino",
        "lechuga",
        "nevera",
        "macerar",
        "sangria",
    ],
    // 2: Repostería, dulces caseros, meriendas y postres
    &[
        "dulce",
        "postre",
        "postres",
        "merienda",
        "desayuno",
        "cumpleanos",
        "reposteria",
        "goloso",
        "bizcocho",
        "tarta",
        "flan",
        "natillas",
        "torrijas",
        "torrija",
        "arroz con leche",
        "azucar",
        "miel",
        "canela",
        "vainilla",
        "chocolate",
        "cacao",
        "leche condensada",
        "caramelo",
    ],
    // 3: Cocina marinera, pescado y marisco
    &[
        "mar",
        "marinero",
        "marinera",
        "pescado",
        "marisco",
        "costa",
        "merluza",
        "bacalao",
        "bonito",
        "atun",
        "salmon",
        "sardinas",
        "boquerones",
        "almejas",
        "mejillones",
        "gambas",
        "langostinos",
        "calamares",
        "calamar",
        "pulpo",
        "sepia",
        "fumet",
        "pil pil",
    ],
    // 4: Tapas, picoteo, frituras crujientes y aperitivos
    &[
        "tapa",
        "tapas",
        "aperitivo",
        "picoteo",
        "compartir",
        "crujiente",
        "crujientes",
        "dorado",
        "fritura",
        "freir",
        "rebozar",
        "croquetas",
        "romana",
        "ajillo",
        "bravas",
        "tortilla",
        "taberna",
    ],
    // 5: Carnes, aves, asados y embutidos tradicionales
    &[
        "carne",
        "carnico",
        "pollo",
        "conejo",
        "ternera",
        "cerdo",
        "cordero",
        "albondigas",
        "carne picada",
        "jamon",
        "iberico",
        "chorizo",
        "morcilla",
        "panceta",
        "compango",
    ],
    // 6: Picante, intenso y especiado
    &[
        "picante",
        "chispa",
        "alegre",
        "intenso",
        "especiado",
        "guindilla",
        "guindillas",
        "cayena",
        "chile",
        "pimenton picante",
        "ajo",
        "alioli",
    ],
    // 7: Verduras, huerta y cocina vegetal
    &[
        "verdura",
        "verduras",
        "hortalizas",
        "huerta",
        "vegetal",
        "vegetariano",
        "vegano",
        "calabaza",
        "zanahoria",
        "puerro",
        "pimiento",
        "tomate",
        "calabacin",
        "berenjena",
        "espinacas",
        "guisantes",
        "judias verdes",
        "patata",
        "patatas",
    ],
    // 8: Arroces, cereales y comidas de domingo en familia
    &[
        "domingo", "festivo", "familia", "familiar", "paella", "arroz", "bomba", "azafran",
        "romero", "pasta", "fideos",
    ],
    // 9: Horno y asados
    &[
        "horno",
        "hornear",
        "asado",
        "asada",
        "gratinar",
        "molde",
        "bano maria",
    ],
    // 10: Salsas, emulsiones y aliños
    &[
        "salsa",
        "untar",
        "acompanar",
        "aderezo",
        "alino",
        "emulsion",
        "emulsionar",
        "alioli",
        "mayonesa",
        "mahonesa",
        "vinagreta",
        "batidora",
    ],
    // 11: Bebidas, cócteles y refrescos caseros
    &[
        "bebida", "beber", "brindar", "copa", "jarra", "sangria", "vino", "zumo", "batido",
        "limonada", "horchata",
    ],
];

/// Motor determinista ligero en Rust puro (`< 0.5 ms`, 0 descargas).
/// Combina proyección matricial de *feature hashing* léxico (palabras, bigramas y 4-gramas) con
/// coordenadas semánticas culinarias, produciendo vectores unitarios `FLOAT[256]`.
pub struct DeterministicEmbedder {
    projection: Vec<f32>, // [FEATURE_HASH_DIM, EMBEDDING_DIM] en orden por filas
}

impl DeterministicEmbedder {
    pub fn new() -> Result<Self, EmbedError> {
        // Matriz pseudo-ortogonal determinista generada con SplitMix64 fijo (reproducible en iOS/Android/Web/Linux)
        let mut weights = Vec::with_capacity(FEATURE_HASH_DIM * EMBEDDING_DIM);
        let mut state: u64 = 0xC0C1_4A4E_2026_0256;
        let scale = 1.0_f32 / (FEATURE_HASH_DIM as f32).sqrt();
        for _ in 0..(FEATURE_HASH_DIM * EMBEDDING_DIM) {
            state = splitmix64_next(&mut state);
            // Mapear a [-1.0, 1.0] * scale
            let unit = ((state >> 11) as f64) * (1.0 / ((1_u64 << 53) as f64));
            let signed = ((unit * 2.0) - 1.0) as f32;
            weights.push(signed * scale);
        }
        Ok(Self {
            projection: weights,
        })
    }

    fn embed_text(&self, raw_text: &str) -> Result<EmbeddingVec, EmbedError> {
        let norm = normalize_search_text(raw_text);
        if norm.is_empty() {
            return Ok(canonical_unit_fallback());
        }

        let mut features = vec![0.0_f32; FEATURE_HASH_DIM];
        let words: Vec<&str> = norm.split_whitespace().collect();

        // 1. Anclas semánticas culinarias (ocupan los primeros slots con ganancia semántica alta)
        let padded_norm = format!(" {norm} ");
        let explicitly_cold_dish = padded_norm.contains(" gazpacho ")
            || padded_norm.contains(" salmorejo ")
            || padded_norm.contains(" sangria ")
            || padded_norm.contains(" muy frio ")
            || padded_norm.contains(" servir frio ")
            || padded_norm.contains(" enfriar en nevera ");

        for (cluster_idx, terms) in CULINARY_CONCEPT_CLUSTERS.iter().enumerate() {
            if cluster_idx == 0 && explicitly_cold_dish {
                continue;
            }
            let mut hits = 0_u32;
            for term in *terms {
                let needle = format!(" {term} ");
                if padded_norm.contains(&needle) {
                    hits += 1;
                }
            }
            if hits > 0 {
                // Activación sublineal suave para que coincidir 1 término de consulta con 4 de receta alinee sus vectores
                let activation = (1.0 + f64::from(hits)).ln() as f32 * 4.2;
                let base_slot = (cluster_idx * 4) % FEATURE_HASH_DIM;
                features[base_slot] += activation;
                features[(base_slot + 1) % FEATURE_HASH_DIM] += activation * 0.85;
            }
        }

        // 2. Unigramas y bigramas con signed feature hashing
        let reserved = CULINARY_CONCEPT_CLUSTERS.len() * 4;
        let hash_span = FEATURE_HASH_DIM - reserved;
        for (i, &w) in words.iter().enumerate() {
            if w.len() >= 2 {
                accumulate_hashed_feature(&mut features, reserved, hash_span, w, 1.35);
            }
            if i + 1 < words.len() {
                let bigram = format!("{w}_{}", words[i + 1]);
                accumulate_hashed_feature(&mut features, reserved, hash_span, &bigram, 1.0);
            }
            // 3. 4-gramas de caracteres para tolerancia morfológica ("calentito" <-> "caliente", "estofadas" <-> "estofado")
            let bytes = w.as_bytes();
            if bytes.len() >= 4 {
                for win in bytes.windows(4) {
                    if let Ok(gram) = std::str::from_utf8(win) {
                        accumulate_hashed_feature(&mut features, reserved, hash_span, gram, 0.35);
                    }
                }
            }
        }

        // Proyección matricial determinista: [1, 512] x [512, 256] -> [256]
        let mut raw_vec = [0.0_f32; EMBEDDING_DIM];
        for (row_idx, &feat_val) in features.iter().enumerate() {
            if feat_val == 0.0 {
                continue;
            }
            let row = &self.projection[row_idx * EMBEDDING_DIM..(row_idx + 1) * EMBEDDING_DIM];
            for (out, &w) in raw_vec.iter_mut().zip(row.iter()) {
                *out += feat_val * w;
            }
        }
        Ok(l2_normalize_256(&raw_vec))
    }
}

impl TextEmbedder for DeterministicEmbedder {
    fn embed_query(&self, query: &str) -> Result<EmbeddingVec, EmbedError> {
        self.embed_text(query)
    }

    fn embed_passage(&self, passage: &str) -> Result<EmbeddingVec, EmbedError> {
        self.embed_text(passage)
    }
}

/// Fachada unificada de embeddings locales (`Candle` neuronal opcional o determinista ligero).
pub enum LocalEmbedder {
    #[cfg(feature = "candle")]
    CandleBert(Box<CandleBertEmbedder>),
    Deterministic(DeterministicEmbedder),
}

impl LocalEmbedder {
    /// Inicializa el modo ligero determinista offline (ideal para tests rápidos y fallback sin pesos descargados).
    pub fn deterministic_offline() -> Result<Self, EmbedError> {
        Ok(Self::Deterministic(DeterministicEmbedder::new()?))
    }

    /// Carga un perfil concreto desde `assets/models/` verificando sus sumas SHA-256 contra `manifest.json`.
    #[cfg(feature = "candle")]
    pub fn load_verified_profile(
        models_root: impl AsRef<Path>,
        profile_name: Option<&str>,
    ) -> Result<Self, EmbedError> {
        let root = models_root.as_ref();
        let manifest = ModelManifest::from_path(root.join("manifest.json"))?;
        let chosen = profile_name.unwrap_or(&manifest.default_profile);
        let spec = manifest
            .profiles
            .get(chosen)
            .ok_or_else(|| EmbedError::UnknownProfile(chosen.to_string()))?;
        let model_dir = root.join(chosen);
        let bert = CandleBertEmbedder::load_from_dir(model_dir, Some(spec))?;
        Ok(Self::CandleBert(Box::new(bert)))
    }

    /// Devuelve un error explícito si la característica `candle` no fue habilitada en compilación.
    #[cfg(not(feature = "candle"))]
    pub fn load_verified_profile(
        _models_root: impl AsRef<Path>,
        _profile_name: Option<&str>,
    ) -> Result<Self, EmbedError> {
        Err(EmbedError::Candle(
            "el motor neuronal 'candle' no está habilitado en esta compilación".to_string(),
        ))
    }

    /// Intenta cargar el modelo neuronal verificado desde `models_root` y, si aún no se han descargado los pesos,
    /// degrada limpiamente al motor determinista offline `FLOAT[256]`.
    pub fn auto_load(models_root: impl AsRef<Path>) -> Result<Self, EmbedError> {
        #[cfg(feature = "candle")]
        {
            match Self::load_verified_profile(models_root, None) {
                Ok(neural) => Ok(neural),
                Err(EmbedError::MissingModelFile(_) | EmbedError::Io(_)) => {
                    Self::deterministic_offline()
                }
                Err(err) => Err(err),
            }
        }
        #[cfg(not(feature = "candle"))]
        {
            let _ = models_root;
            Self::deterministic_offline()
        }
    }

    pub const fn is_neural(&self) -> bool {
        #[cfg(feature = "candle")]
        {
            matches!(self, Self::CandleBert(_))
        }
        #[cfg(not(feature = "candle"))]
        {
            false
        }
    }
}

impl TextEmbedder for LocalEmbedder {
    fn embed_query(&self, query: &str) -> Result<EmbeddingVec, EmbedError> {
        match self {
            #[cfg(feature = "candle")]
            Self::CandleBert(m) => m.embed_query(query),
            Self::Deterministic(d) => d.embed_query(query),
        }
    }

    fn embed_passage(&self, passage: &str) -> Result<EmbeddingVec, EmbedError> {
        match self {
            #[cfg(feature = "candle")]
            Self::CandleBert(m) => m.embed_passage(passage),
            Self::Deterministic(d) => d.embed_passage(passage),
        }
    }
}

/// Construye una representación textual rica de `RecipeDocV1` para su vectorización semántica.
pub fn format_recipe_for_embedding(recipe: &RecipeDocV1) -> String {
    let category_tags = match recipe.category {
        DishCategory::Starter => "entrante aperitivo tapa",
        DishCategory::Main => "plato principal comida cena",
        DishCategory::Soup => "sopa crema cuchara caldo",
        DishCategory::Dessert => "postre dulce merienda reposteria",
        DishCategory::Sauce => "salsa aderezo emulsion",
        DishCategory::Drink => "bebida refresco jarra",
    };

    let mut flavor_tags = Vec::new();
    if recipe.flavors.spicy >= 2 {
        flavor_tags.push("picante");
    }
    if recipe.flavors.sweet >= 3 {
        flavor_tags.push("dulce");
    }
    if recipe.flavors.umami >= 3 {
        flavor_tags.push("sabroso reconfortante");
    }

    let ingredients_str = recipe
        .ingredients
        .iter()
        .map(|i| i.display_text.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    let steps_str = recipe
        .steps
        .iter()
        .map(|s| s.instruction.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    let note = recipe.author_note.as_deref().unwrap_or("");

    format!(
        "{} | {} {} | {} | Ingredientes: {} | Preparacion: {}",
        recipe.title,
        category_tags,
        flavor_tags.join(" "),
        note,
        ingredients_str,
        steps_str
    )
}

/// Calcula la similitud coseno exacta entre dos vectores de `256` dimensiones.
pub fn cosine_similarity(a: &EmbeddingVec, b: &EmbeddingVec) -> f32 {
    let mut dot = 0.0_f32;
    let mut norm_a = 0.0_f32;
    let mut norm_b = 0.0_f32;
    for i in 0..EMBEDDING_DIM {
        dot += a[i] * b[i];
        norm_a += a[i] * a[i];
        norm_b += b[i] * b[i];
    }
    let denom = (norm_a * norm_b).sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

#[cfg(feature = "candle")]
fn matryoshka_truncate_and_normalize(raw: &[f32], hidden_size: usize) -> EmbeddingVec {
    let mut slice = [0.0_f32; EMBEDDING_DIM];
    if raw.len() >= EMBEDDING_DIM {
        slice.copy_from_slice(&raw[..EMBEDDING_DIM]);
    } else if !raw.is_empty() {
        let span = hidden_size.min(raw.len()).max(1);
        for (i, slot) in slice.iter_mut().enumerate() {
            *slot = raw[i % span];
        }
    }
    l2_normalize_256(&slice)
}

fn l2_normalize_256(raw: &[f32]) -> EmbeddingVec {
    let mut out = [0.0_f32; EMBEDDING_DIM];
    let limit = raw.len().min(EMBEDDING_DIM);
    out[..limit].copy_from_slice(&raw[..limit]);

    let norm_sq: f32 = out.iter().map(|v| v * v).sum();
    if norm_sq <= 1e-12 || !norm_sq.is_finite() {
        return canonical_unit_fallback();
    }
    let inv_norm = 1.0_f32 / norm_sq.sqrt();
    for val in &mut out {
        *val *= inv_norm;
    }
    out
}

const fn canonical_unit_fallback() -> EmbeddingVec {
    let mut v = [0.0_f32; EMBEDDING_DIM];
    v[0] = 1.0;
    v
}

const fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in data {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01B3);
    }
    hash
}

fn accumulate_hashed_feature(
    features: &mut [f32],
    offset: usize,
    span: usize,
    token: &str,
    weight: f32,
) {
    if span == 0 {
        return;
    }
    let h = fnv1a_64(token.as_bytes());
    let idx = offset + ((h as usize) % span);
    let sign = if (h >> 63) == 0 { 1.0_f32 } else { -1.0_f32 };
    features[idx] += sign * weight;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "candle")]
    use candle_nn::VarMap;

    #[test]
    fn deterministic_offline_embedder_produces_unit_256d_and_captures_rainy_day_semantics() {
        let embedder = LocalEmbedder::deterministic_offline().expect("offline embedder");
        assert!(!embedder.is_neural());

        let q_rain = embedder
            .embed_query("algo caliente para un día de lluvia")
            .expect("embed query");
        assert_eq!(q_rain.len(), EMBEDDING_DIM);
        let norm: f32 = q_rain.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!(
            (norm - 1.0).abs() < 1e-4,
            "norma L2 esperada 1.0, obtenida {norm}"
        );

        let v_lentejas = embedder
            .embed_passage("Lentejas estofadas de la abuela con chorizo cocidas a fuego lento")
            .expect("lentejas");
        let v_sangria = embedder
            .embed_passage("Sangría fría de verano con vino tinto, naranja y melocotón")
            .expect("sangria");
        let v_bizcocho = embedder
            .embed_passage("Bizcocho dulce de yogur y azúcar horneado en molde")
            .expect("bizcocho");

        let sim_lentejas = cosine_similarity(&q_rain, &v_lentejas);
        let sim_sangria = cosine_similarity(&q_rain, &v_sangria);
        let sim_bizcocho = cosine_similarity(&q_rain, &v_bizcocho);

        assert!(
            sim_lentejas > sim_sangria + 0.25 && sim_lentejas > sim_bizcocho + 0.25,
            "similitud semántica insuficiente: lentejas={sim_lentejas}, sangria={sim_sangria}, bizcocho={sim_bizcocho}"
        );
    }

    #[cfg(feature = "candle")]
    #[test]
    fn candle_bert_pipeline_runs_forward_pooling_and_matryoshka_256d_on_cpu() {
        let device = Device::Cpu;
        let config = BertConfig {
            vocab_size: 32,
            hidden_size: 384,
            num_hidden_layers: 1,
            num_attention_heads: 4,
            intermediate_size: 512,
            max_position_embeddings: 64,
            ..BertConfig::default()
        };

        let varmap = VarMap::new();
        let vb = VarBuilder::from_varmap(&varmap, DTYPE, &device);
        let model = BertModel::load(vb, &config).expect("synthetic BertModel");

        let minimal_tokenizer_json = r#"{
            "version": "1.0",
            "truncation": null,
            "padding": null,
            "added_tokens": [],
            "normalizer": null,
            "pre_tokenizer": { "type": "Whitespace" },
            "post_processor": null,
            "decoder": null,
            "model": {
                "type": "WordLevel",
                "vocab": {
                    "[UNK]": 0,
                    "query:": 1,
                    "guiso": 2,
                    "caliente": 3,
                    "de": 4,
                    "lentejas": 5
                },
                "unk_token": "[UNK]"
            }
        }"#;
        let tokenizer =
            Tokenizer::from_bytes(minimal_tokenizer_json.as_bytes()).expect("json tokenizer");

        let bert_embedder =
            CandleBertEmbedder::from_components(model, tokenizer, device, 384, true);
        let vec = bert_embedder
            .embed_query("guiso caliente de lentejas")
            .expect("candle forward");

        assert_eq!(vec.len(), EMBEDDING_DIM);
        let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4);
    }

    #[test]
    fn sha256_verification_detects_tampering_and_validates_manifest() {
        let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("root")
            .join("assets/models/manifest.json");
        let manifest = ModelManifest::from_path(&manifest_path).expect("valid manifest.json");
        assert_eq!(manifest.embedding_dim, 256);
        assert!(manifest.profiles.contains_key("bge-micro-v2"));
        assert!(manifest.profiles.contains_key("multilingual-e5-small"));

        let hash_of_manifest = compute_file_sha256(&manifest_path).expect("sha256");
        assert_eq!(hash_of_manifest.len(), 64);

        // Verificar rechazo inmediato ante hash SHA-256 incorrecto
        let mut fake_spec = ModelProfileSpec {
            repo_id: "test/repo".to_string(),
            use_e5_prefix: false,
            approx_size_mb: 1,
            files: BTreeMap::new(),
        };
        fake_spec.files.insert(
            "manifest.json".to_string(),
            "0000000000000000000000000000000000000000000000000000000000000000".to_string(),
        );
        let models_dir = manifest_path.parent().expect("assets/models");
        assert!(matches!(
            verify_model_directory(models_dir, &fake_spec),
            Err(EmbedError::ChecksumMismatch { .. })
        ));
    }
}
