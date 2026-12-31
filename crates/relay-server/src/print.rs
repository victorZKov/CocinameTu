use recetario_domain::new_uuid_v7;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errores del conector desacoplado de impresión bajo demanda (Print-on-Demand).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum PrintProviderError {
    #[error("parámetros físicos del libro inválidos: {0}")]
    InvalidSpec(String),

    #[error("error del proveedor externo de impresión: {0}")]
    Upstream(String),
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

/// Respuesta con URL de pago (ej. Stripe Checkout) y referencia de orden temporal (borrado 72 h).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintCheckoutResponse {
    pub order_id: String,
    pub checkout_url: String,
    pub pdf_upload_ttl_seconds: u32,
}

/// Trait desacoplado para adaptadores Print-on-Demand (Lulu Print API, Gelato API o estimador local).
pub trait PrintProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;

    fn quote(&self, req: &PrintQuoteRequest) -> Result<PrintQuoteResponse, PrintProviderError>;

    fn create_checkout(
        &self,
        req: &PrintCheckoutRequest,
    ) -> Result<PrintCheckoutResponse, PrintProviderError>;
}

/// Proveedor local determinista de presupuestos y simulación de checkout (sin dependencia de claves privadas externas).
#[derive(Debug, Clone, Default)]
pub struct LocalEstimatorPrintProvider;

impl PrintProvider for LocalEstimatorPrintProvider {
    fn provider_name(&self) -> &'static str {
        "local_pod_estimator"
    }

    fn quote(&self, req: &PrintQuoteRequest) -> Result<PrintQuoteResponse, PrintProviderError> {
        if req.page_count < 16 || req.page_count > 800 {
            return Err(PrintProviderError::InvalidSpec(
                "page_count debe estar entre 16 y 800 páginas".to_string(),
            ));
        }
        if req.copies == 0 || req.copies > 200 {
            return Err(PrintProviderError::InvalidSpec(
                "copies debe estar entre 1 y 200 ejemplares".to_string(),
            ));
        }
        if req.country_code.trim().len() != 2 {
            return Err(PrintProviderError::InvalidSpec(
                "country_code debe ser ISO-3166 alfa-2 (ej. 'ES')".to_string(),
            ));
        }

        let binding_base_cents: u32 = match req.binding_type.as_str() {
            "hardcover" => 1_150,
            "paperback" => 590,
            "coil" => 680,
            other => {
                return Err(PrintProviderError::InvalidSpec(format!(
                    "binding_type no soportado: '{other}'"
                )));
            }
        };

        let per_page_cents: u32 = 6;
        let unit_print = binding_base_cents + u32::from(req.page_count) * per_page_cents;
        let printing_cents = unit_print * u32::from(req.copies);
        let shipping_cents = if req.country_code.eq_ignore_ascii_case("ES") {
            495 + (u32::from(req.copies.saturating_sub(1)) * 120)
        } else {
            990 + (u32::from(req.copies.saturating_sub(1)) * 220)
        };

        Ok(PrintQuoteResponse {
            quote_id: new_uuid_v7(),
            provider_name: self.provider_name().to_string(),
            currency: "EUR".to_string(),
            printing_cents,
            shipping_cents,
            total_cents: printing_cents + shipping_cents,
            estimated_delivery_days: 7,
        })
    }

    fn create_checkout(
        &self,
        req: &PrintCheckoutRequest,
    ) -> Result<PrintCheckoutResponse, PrintProviderError> {
        if req.quote_id.trim().is_empty() {
            return Err(PrintProviderError::InvalidSpec(
                "quote_id vacío".to_string(),
            ));
        }
        if req.interior_pdf_sha256.len() != 64 || req.cover_pdf_sha256.len() != 64 {
            return Err(PrintProviderError::InvalidSpec(
                "los hashes SHA-256 de interior.pdf y cover.pdf deben tener 64 caracteres hex"
                    .to_string(),
            ));
        }

        let order_id = new_uuid_v7();
        Ok(PrintCheckoutResponse {
            checkout_url: format!("https://checkout.cocinametu.local/orders/{order_id}"),
            order_id,
            pdf_upload_ttl_seconds: 72 * 3600,
        })
    }
}
