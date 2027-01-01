use recetario_domain::new_uuid_v7;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const MAX_TRIM_SIZE_CHARS: usize = 32;
const MAX_QUOTE_ID_CHARS: usize = 64;

pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Errores del conector desacoplado de impresión bajo demanda (Print-on-Demand).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum PrintProviderError {
    #[error("parámetros físicos del libro inválidos: {0}")]
    InvalidSpec(String),

    #[error("error del proveedor externo de impresión: {0}")]
    Upstream(String),

    /// El adaptador no puede crear pedidos: el servidor no tiene ninguna imprenta configurada.
    #[error("pedidos de impresión no disponibles: {0}")]
    Unavailable(String),
}

/// Solicitud de presupuesto físico de impresión + envío (`POST /v1/print/quote`).
/// El servidor solo recibe metadatos físicos (páginas, formato, encuadernación, país), nunca texto de recetas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintQuoteRequest {
    pub page_count: u16,
    pub trim_size: String,
    pub binding_type: String,
    pub paper_ppi: u16,
    pub copies: u16,
    pub country_code: String,
    pub postal_code: String,
}

/// Respuesta de presupuesto de impresión y envío en céntimos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintQuoteResponse {
    pub quote_id: String,
    pub provider_name: String,
    pub currency: String,
    pub printing_cents: u32,
    pub shipping_cents: u32,
    pub total_cents: u32,
    pub estimated_delivery_days: u8,
}

/// Solicitud de inicio de fabricación y pago (`POST /v1/print/checkout`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintCheckoutRequest {
    pub quote_id: String,
    pub page_count: u16,
    pub trim_size: String,
    pub binding_type: String,
    pub copies: u16,
    pub country_code: String,
    pub postal_code: String,
    pub interior_pdf_sha256: String,
    pub cover_pdf_sha256: String,
}

/// Respuesta con la URL del checkout y la referencia de pedido temporal (borrado a las 72 h).
/// El cliente sube los PDF a `PUT /v1/print/files/{order_id}/interior.pdf` y `.../cover.pdf` antes de
/// abrir `checkout_url`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintCheckoutResponse {
    pub order_id: String,
    pub checkout_url: String,
    pub pdf_upload_ttl_seconds: u32,
}

/// Trait desacoplado para adaptadores Print-on-Demand (checkout alojado, Lulu Print API, Gelato API o
/// estimador local).
pub trait PrintProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;

    fn quote(&self, req: &PrintQuoteRequest) -> Result<PrintQuoteResponse, PrintProviderError>;

    fn create_checkout(
        &self,
        req: &PrintCheckoutRequest,
    ) -> Result<PrintCheckoutResponse, PrintProviderError>;
}

fn binding_base_cents(binding_type: &str) -> Result<u32, PrintProviderError> {
    match binding_type {
        "hardcover" => Ok(1_150),
        "paperback" => Ok(590),
        "coil" => Ok(680),
        other => Err(PrintProviderError::InvalidSpec(format!(
            "binding_type no soportado: '{other}'"
        ))),
    }
}

fn validate_bounded_printable(
    value: &str,
    field: &str,
    max_chars: usize,
) -> Result<(), PrintProviderError> {
    if value.trim().is_empty() {
        return Err(PrintProviderError::InvalidSpec(format!("{field} vacío")));
    }
    if value.chars().count() > max_chars {
        return Err(PrintProviderError::InvalidSpec(format!(
            "{field} no puede superar {max_chars} caracteres"
        )));
    }
    if !value.chars().all(|c| !c.is_control()) {
        return Err(PrintProviderError::InvalidSpec(format!(
            "{field} contiene caracteres no imprimibles"
        )));
    }
    Ok(())
}

/// Valida los parámetros físicos del libro compartidos entre `/v1/print/quote` y `/v1/print/checkout`.
fn validate_physical_spec(
    page_count: u16,
    copies: u16,
    country_code: &str,
    binding_type: &str,
) -> Result<(), PrintProviderError> {
    if !(16..=800).contains(&page_count) {
        return Err(PrintProviderError::InvalidSpec(
            "page_count debe estar entre 16 y 800 páginas".to_string(),
        ));
    }
    if copies == 0 || copies > 200 {
        return Err(PrintProviderError::InvalidSpec(
            "copies debe estar entre 1 y 200 ejemplares".to_string(),
        ));
    }
    let country = country_code.trim();
    if country.len() != 2 || !country.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(PrintProviderError::InvalidSpec(
            "country_code debe ser ISO-3166 alfa-2 (ej. 'ES')".to_string(),
        ));
    }
    binding_base_cents(binding_type)?;
    Ok(())
}

/// Presupuesto determinista de impresión y envío, compartido por el estimador local y el adaptador de
/// checkout alojado. Solo usa metadatos físicos del libro (páginas, encuadernación, copias, país).
pub fn estimate_quote(
    req: &PrintQuoteRequest,
    provider_name: &str,
) -> Result<PrintQuoteResponse, PrintProviderError> {
    validate_physical_spec(
        req.page_count,
        req.copies,
        &req.country_code,
        &req.binding_type,
    )?;
    validate_bounded_printable(&req.trim_size, "trim_size", MAX_TRIM_SIZE_CHARS)?;
    let binding_base_cents = binding_base_cents(&req.binding_type)?;

    let per_page_cents: u32 = 6;
    let unit_print = binding_base_cents + u32::from(req.page_count) * per_page_cents;
    let printing_cents = unit_print * u32::from(req.copies);
    let shipping_cents = if req.country_code.trim().eq_ignore_ascii_case("ES") {
        495 + (u32::from(req.copies.saturating_sub(1)) * 120)
    } else {
        990 + (u32::from(req.copies.saturating_sub(1)) * 220)
    };

    Ok(PrintQuoteResponse {
        quote_id: new_uuid_v7(),
        provider_name: provider_name.to_string(),
        currency: "EUR".to_string(),
        printing_cents,
        shipping_cents,
        total_cents: printing_cents + shipping_cents,
        estimated_delivery_days: 7,
    })
}

/// Validación común de una solicitud de checkout: presupuesto, parámetros físicos y hashes SHA-256 hex.
pub fn validate_checkout_request(req: &PrintCheckoutRequest) -> Result<(), PrintProviderError> {
    validate_bounded_printable(&req.quote_id, "quote_id", MAX_QUOTE_ID_CHARS)?;
    validate_bounded_printable(&req.trim_size, "trim_size", MAX_TRIM_SIZE_CHARS)?;
    validate_physical_spec(
        req.page_count,
        req.copies,
        &req.country_code,
        &req.binding_type,
    )?;
    if !is_sha256_hex(&req.interior_pdf_sha256) || !is_sha256_hex(&req.cover_pdf_sha256) {
        return Err(PrintProviderError::InvalidSpec(
            "los hashes SHA-256 de interior.pdf y cover.pdf deben ser 64 caracteres hexadecimales"
                .to_string(),
        ));
    }
    Ok(())
}

/// Proveedor local determinista de presupuestos (sin dependencia de claves privadas externas).
///
/// Solo calcula presupuestos. No hay ninguna imprenta detrás, así que `create_checkout` no crea
/// pedidos: devuelve `PrintProviderError::Unavailable` y el relay no registra nada ni acepta PDF.
#[derive(Debug, Clone, Default)]
pub struct LocalEstimatorPrintProvider;

impl PrintProvider for LocalEstimatorPrintProvider {
    fn provider_name(&self) -> &'static str {
        "local_pod_estimator"
    }

    fn quote(&self, req: &PrintQuoteRequest) -> Result<PrintQuoteResponse, PrintProviderError> {
        estimate_quote(req, self.provider_name())
    }

    fn create_checkout(
        &self,
        req: &PrintCheckoutRequest,
    ) -> Result<PrintCheckoutResponse, PrintProviderError> {
        validate_checkout_request(req)?;

        Err(PrintProviderError::Unavailable(
            "este servidor calcula presupuestos, pero no tiene ninguna imprenta configurada"
                .to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_estimator_quotes_es_and_international_shipping() {
        let provider = LocalEstimatorPrintProvider;
        let es_quote = provider
            .quote(&PrintQuoteRequest {
                page_count: 100,
                trim_size: "170x240mm".to_string(),
                binding_type: "hardcover".to_string(),
                paper_ppi: 400,
                copies: 2,
                country_code: "es".to_string(),
                postal_code: "46001".to_string(),
            })
            .expect("presupuesto ES");

        assert_eq!(es_quote.provider_name, "local_pod_estimator");
        assert_eq!(es_quote.currency, "EUR");
        assert_eq!(es_quote.printing_cents, (1_150 + 600) * 2);
        assert_eq!(es_quote.shipping_cents, 495 + 120);
        assert_eq!(
            es_quote.total_cents,
            es_quote.printing_cents + es_quote.shipping_cents
        );

        let intl_quote = provider
            .quote(&PrintQuoteRequest {
                page_count: 100,
                trim_size: "170x240mm".to_string(),
                binding_type: "paperback".to_string(),
                paper_ppi: 400,
                copies: 1,
                country_code: "FR".to_string(),
                postal_code: "75001".to_string(),
            })
            .expect("presupuesto FR");
        assert_eq!(intl_quote.printing_cents, 590 + 600);
        assert_eq!(intl_quote.shipping_cents, 990);
    }

    #[test]
    fn local_estimator_rejects_checkout_and_invalid_specs() {
        let provider = LocalEstimatorPrintProvider;
        let err = provider
            .create_checkout(&PrintCheckoutRequest {
                quote_id: "q1".to_string(),
                page_count: 96,
                trim_size: "170x240mm".to_string(),
                binding_type: "coil".to_string(),
                copies: 1,
                country_code: "ES".to_string(),
                postal_code: "46001".to_string(),
                interior_pdf_sha256: "a".repeat(64),
                cover_pdf_sha256: "b".repeat(64),
            })
            .expect_err("checkout unavailable");
        assert!(matches!(err, PrintProviderError::Unavailable(_)));
        assert!(is_sha256_hex(&"a1".repeat(32)));
        assert!(!is_sha256_hex(&"g1".repeat(32)));
    }
}
