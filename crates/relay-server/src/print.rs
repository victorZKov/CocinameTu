use recetario_domain::new_uuid_v7;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::storage::{generate_opaque_id, PrintFileKind};

/// Tiempo que el relay conserva los PDF de imprenta de un pedido antes de purgarlos (72 h).
pub const PRINT_FILE_TTL_SECONDS: u32 = 72 * 3600;
const MAX_TRIM_SIZE_CHARS: usize = 32;
const MAX_QUOTE_ID_CHARS: usize = 64;

pub(crate) fn is_sha256_hex(s: &str) -> bool {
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
fn estimate_quote(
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
fn validate_checkout_request(req: &PrintCheckoutRequest) -> Result<(), PrintProviderError> {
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

/// Ruta pública temporal de un PDF de imprenta dentro del relay (`/v1/print/files/{order_id}/interior.pdf`).
pub fn print_file_public_path(order_id: &str, kind: PrintFileKind) -> String {
    format!("/v1/print/files/{order_id}/{}", kind.file_name())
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

/// Adaptador recomendado: checkout alojado por el proveedor de impresión (flujo tipo Peecho Plug & Print).
///
/// El relay no cobra ni guarda direcciones: `create_checkout` genera un `order_id` aleatorio y devuelve una
/// URL del checkout del proveedor que lleva como parámetros las URL temporales (72 h) de `interior.pdf` y
/// `cover.pdf` servidas por este mismo relay. El proveedor recoge la dirección de envío y el pago en su
/// propia página. No se reenvía el código postal ni ningún dato personal.
///
/// Los nombres de los parámetros de la URL (`interior_url`, `cover_url`, `reference`, `pages`, `binding`,
/// `trim_size`, `copies`, `country`, `merchant_id`) son los de este adaptador genérico; al contratar un
/// proveedor concreto hay que ajustarlos a los que documente su checkout.
#[derive(Debug, Clone)]
pub struct HostedCheckoutPrintProvider {
    checkout_base_url: String,
    public_files_base_url: String,
    merchant_id: Option<String>,
}

impl HostedCheckoutPrintProvider {
    /// - `checkout_base_url`: página de checkout del proveedor (`PRINT_CHECKOUT_BASE_URL`).
    /// - `public_files_base_url`: origen público de este relay desde el que el proveedor descargará los PDF
    ///   (por ejemplo `https://cocinametu.es`).
    pub fn new(
        checkout_base_url: impl Into<String>,
        public_files_base_url: impl Into<String>,
    ) -> Result<Self, PrintProviderError> {
        let checkout_base_url = checkout_base_url.into().trim().to_string();
        let public_files_base_url = public_files_base_url
            .into()
            .trim()
            .trim_end_matches('/')
            .to_string();
        for (label, url) in [
            ("checkout_base_url", &checkout_base_url),
            ("public_files_base_url", &public_files_base_url),
        ] {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(PrintProviderError::InvalidSpec(format!(
                    "{label} debe ser una URL http(s) absoluta"
                )));
            }
        }
        Ok(Self {
            checkout_base_url,
            public_files_base_url,
            merchant_id: None,
        })
    }

    /// Identificador de comercio que algunos proveedores exigen en la URL del checkout.
    pub fn with_merchant_id(mut self, merchant_id: Option<String>) -> Self {
        self.merchant_id = merchant_id
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        self
    }

    /// URL pública temporal de uno de los PDF del pedido.
    pub fn file_url(&self, order_id: &str, kind: PrintFileKind) -> String {
        format!(
            "{}{}",
            self.public_files_base_url,
            print_file_public_path(order_id, kind)
        )
    }
}

impl PrintProvider for HostedCheckoutPrintProvider {
    fn provider_name(&self) -> &'static str {
        "hosted_checkout"
    }

    fn quote(&self, req: &PrintQuoteRequest) -> Result<PrintQuoteResponse, PrintProviderError> {
        estimate_quote(req, self.provider_name())
    }

    fn create_checkout(
        &self,
        req: &PrintCheckoutRequest,
    ) -> Result<PrintCheckoutResponse, PrintProviderError> {
        validate_checkout_request(req)?;

        let order_id = generate_opaque_id().map_err(|e| {
            PrintProviderError::Upstream(format!(
                "no se pudo generar un identificador de pedido aleatorio: {e}"
            ))
        })?;

        let mut query: Vec<(&str, String)> = vec![
            (
                "interior_url",
                self.file_url(&order_id, PrintFileKind::Interior),
            ),
            ("cover_url", self.file_url(&order_id, PrintFileKind::Cover)),
            ("reference", order_id.clone()),
            ("pages", req.page_count.to_string()),
            ("binding", req.binding_type.clone()),
            ("trim_size", req.trim_size.clone()),
            ("copies", req.copies.to_string()),
            ("country", req.country_code.trim().to_ascii_uppercase()),
        ];
        if let Some(ref merchant_id) = self.merchant_id {
            query.push(("merchant_id", merchant_id.clone()));
        }

        let separator = if self.checkout_base_url.contains('?') {
            '&'
        } else {
            '?'
        };
        let encoded_query = query
            .iter()
            .map(|(key, value)| format!("{key}={}", percent_encode_query_value(value)))
            .collect::<Vec<_>>()
            .join("&");

        Ok(PrintCheckoutResponse {
            checkout_url: format!("{}{separator}{encoded_query}", self.checkout_base_url),
            order_id,
            pdf_upload_ttl_seconds: PRINT_FILE_TTL_SECONDS,
        })
    }
}

/// Codifica un valor de query string dejando sin escapar solo los caracteres no reservados de RFC 3986.
fn percent_encode_query_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkout_request() -> PrintCheckoutRequest {
        PrintCheckoutRequest {
            quote_id: "presupuesto-1".to_string(),
            page_count: 96,
            trim_size: "170x240mm".to_string(),
            binding_type: "coil".to_string(),
            copies: 1,
            country_code: "es".to_string(),
            postal_code: "46001".to_string(),
            interior_pdf_sha256: "a".repeat(64),
            cover_pdf_sha256: "b".repeat(64),
        }
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(
            percent_encode_query_value("https://cocinametu.es/v1/a b?x=1&y=ñ"),
            "https%3A%2F%2Fcocinametu.es%2Fv1%2Fa%20b%3Fx%3D1%26y%3D%C3%B1"
        );
        assert_eq!(percent_encode_query_value("Az09-._~"), "Az09-._~");
    }

    #[test]
    fn hosted_checkout_requires_absolute_http_urls() {
        assert!(
            HostedCheckoutPrintProvider::new("checkout.example", "https://cocinametu.es").is_err()
        );
        assert!(
            HostedCheckoutPrintProvider::new("https://checkout.example", "cocinametu.es").is_err()
        );
        assert!(HostedCheckoutPrintProvider::new(
            "https://checkout.example",
            "https://cocinametu.es"
        )
        .is_ok());
    }

    #[test]
    fn hosted_checkout_url_carries_temporary_pdf_urls_and_no_personal_data() {
        let provider = HostedCheckoutPrintProvider::new(
            "https://checkout.example/start?lang=es",
            "https://cocinametu.es/",
        )
        .expect("proveedor");
        let first = provider
            .create_checkout(&checkout_request())
            .expect("checkout");
        let second = provider
            .create_checkout(&checkout_request())
            .expect("checkout");

        assert_ne!(first.order_id, second.order_id);
        assert_eq!(first.order_id.len(), 32);
        assert_eq!(first.pdf_upload_ttl_seconds, PRINT_FILE_TTL_SECONDS);
        // La base ya traía query string: los parámetros se añaden con `&`.
        assert!(first
            .checkout_url
            .starts_with("https://checkout.example/start?lang=es&interior_url="));
        assert!(first.checkout_url.contains(&format!(
            "cover_url=https%3A%2F%2Fcocinametu.es%2Fv1%2Fprint%2Ffiles%2F{}%2Fcover.pdf",
            first.order_id
        )));
        assert!(first.checkout_url.contains("country=ES"));
        assert!(!first.checkout_url.contains("merchant_id"));
        assert!(!first.checkout_url.contains("46001"));
        assert_eq!(
            provider.file_url(&first.order_id, PrintFileKind::Interior),
            format!(
                "https://cocinametu.es/v1/print/files/{}/interior.pdf",
                first.order_id
            )
        );
    }

    #[test]
    fn hosted_checkout_rejects_missing_quote_or_malformed_hashes() {
        let provider =
            HostedCheckoutPrintProvider::new("https://checkout.example", "https://cocinametu.es")
                .expect("proveedor");
        let mut no_quote = checkout_request();
        no_quote.quote_id = "  ".to_string();
        assert!(matches!(
            provider.create_checkout(&no_quote),
            Err(PrintProviderError::InvalidSpec(_))
        ));
        let mut short_hash = checkout_request();
        short_hash.cover_pdf_sha256 = "abc".to_string();
        assert!(matches!(
            provider.create_checkout(&short_hash),
            Err(PrintProviderError::InvalidSpec(_))
        ));
        let mut non_hex_hash = checkout_request();
        non_hex_hash.interior_pdf_sha256 = "g".repeat(64);
        assert!(matches!(
            provider.create_checkout(&non_hex_hash),
            Err(PrintProviderError::InvalidSpec(_))
        ));
    }

    #[test]
    fn local_estimator_quotes_but_never_creates_an_order() {
        let provider = LocalEstimatorPrintProvider;
        assert!(matches!(
            provider.create_checkout(&checkout_request()),
            Err(PrintProviderError::Unavailable(_))
        ));
    }

    #[test]
    fn checkout_rejects_specs_that_quote_rejects() {
        let local = LocalEstimatorPrintProvider;
        let hosted =
            HostedCheckoutPrintProvider::new("https://checkout.example", "https://cocinametu.es")
                .expect("proveedor");
        let providers: [&dyn PrintProvider; 2] = [&local, &hosted];

        type SpecMutator = fn(&mut PrintQuoteRequest, &mut PrintCheckoutRequest);
        let invalid_cases: [(&str, SpecMutator); 7] = [
            ("páginas < 16", |q, c| {
                q.page_count = 15;
                c.page_count = 15;
            }),
            ("páginas > 800", |q, c| {
                q.page_count = 801;
                c.page_count = 801;
            }),
            ("copias == 0", |q, c| {
                q.copies = 0;
                c.copies = 0;
            }),
            ("copias > 200", |q, c| {
                q.copies = 201;
                c.copies = 201;
            }),
            ("país corto", |q, c| {
                q.country_code = "E".to_string();
                c.country_code = "E".to_string();
            }),
            ("país no alfabético", |q, c| {
                q.country_code = "12".to_string();
                c.country_code = "12".to_string();
            }),
            ("encuadernación desconocida", |q, c| {
                q.binding_type = "leather".to_string();
                c.binding_type = "leather".to_string();
            }),
        ];

        for (label, mutate) in invalid_cases {
            let mut quote_req = PrintQuoteRequest {
                page_count: 96,
                trim_size: "170x240mm".to_string(),
                binding_type: "coil".to_string(),
                paper_ppi: 400,
                copies: 1,
                country_code: "ES".to_string(),
                postal_code: "46001".to_string(),
            };
            let mut ck_req = checkout_request();
            mutate(&mut quote_req, &mut ck_req);

            for provider in providers {
                let q_err = provider
                    .quote(&quote_req)
                    .expect_err(&format!("{label}: quote debería fallar"));
                let c_err = provider
                    .create_checkout(&ck_req)
                    .expect_err(&format!("{label}: checkout debería fallar"));
                assert!(
                    matches!(q_err, PrintProviderError::InvalidSpec(_)),
                    "{label}: quote err inesperado: {q_err:?}"
                );
                assert_eq!(
                    q_err, c_err,
                    "{label}: quote y checkout deben dar el mismo detalle"
                );
            }
        }
    }

    #[test]
    fn checkout_rejects_oversized_trim_size_and_quote_id() {
        let local = LocalEstimatorPrintProvider;
        let hosted =
            HostedCheckoutPrintProvider::new("https://checkout.example", "https://cocinametu.es")
                .expect("proveedor");

        for provider in [&local as &dyn PrintProvider, &hosted as &dyn PrintProvider] {
            let mut long_trim = checkout_request();
            long_trim.trim_size = "x".repeat(33);
            assert!(matches!(
                provider.create_checkout(&long_trim),
                Err(PrintProviderError::InvalidSpec(_))
            ));

            let mut ctrl_trim = checkout_request();
            ctrl_trim.trim_size = "170x240mm\n".to_string();
            assert!(matches!(
                provider.create_checkout(&ctrl_trim),
                Err(PrintProviderError::InvalidSpec(_))
            ));

            let mut long_quote = checkout_request();
            long_quote.quote_id = "q".repeat(65);
            assert!(matches!(
                provider.create_checkout(&long_quote),
                Err(PrintProviderError::InvalidSpec(_))
            ));

            let mut ctrl_quote = checkout_request();
            ctrl_quote.quote_id = "quote\r\n1".to_string();
            assert!(matches!(
                provider.create_checkout(&ctrl_quote),
                Err(PrintProviderError::InvalidSpec(_))
            ));
        }
    }
}
