//! `Strict-Transport-Security`: el servidor envía solo `max-age` salvo que la configuración pida
//! `includeSubDomains` y `preload`, que afectan a todo el dominio de quien despliega.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use recetario_relay_server::{build_relay_router, HstsPolicy, HstsPolicyError, RelayAppState};
use tower::ServiceExt;

/// Valor de la cabecera en una respuesta de la API y en una de la web.
async fn hsts_values(state: RelayAppState) -> Vec<String> {
    let app = build_relay_router(state);
    let mut values = Vec::new();
    for uri in ["/healthz", "/ruta-que-no-existe"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("petición"),
            )
            .await
            .expect("respuesta");
        if uri == "/healthz" {
            assert_eq!(response.status(), StatusCode::OK);
        }
        let headers: Vec<_> = response
            .headers()
            .get_all("strict-transport-security")
            .iter()
            .collect();
        assert_eq!(headers.len(), 1, "{uri}: una sola cabecera HSTS");
        values.push(headers[0].to_str().expect("texto").to_string());
    }
    values
}

#[tokio::test]
async fn hsts_header_has_no_preload_or_subdomains_by_default() {
    for value in hsts_values(RelayAppState::new_in_memory()).await {
        assert_eq!(value, "max-age=31536000");
    }
}

#[tokio::test]
async fn hsts_directives_are_opt_in() {
    let mut state = RelayAppState::new_in_memory();
    state.hsts_policy = HstsPolicy::new(true, true).expect("las dos directivas juntas son válidas");
    for value in hsts_values(state).await {
        assert_eq!(value, "max-age=31536000; includeSubDomains; preload");
    }

    let mut state = RelayAppState::new_in_memory();
    state.hsts_policy = HstsPolicy::new(true, false).expect("solo subdominios es válido");
    for value in hsts_values(state).await {
        assert_eq!(value, "max-age=31536000; includeSubDomains");
    }
}

#[test]
fn hsts_preload_without_subdomains_is_rejected_at_startup() {
    assert_eq!(
        HstsPolicy::new(false, true),
        Err(HstsPolicyError::PreloadWithoutSubdomains)
    );
    assert_eq!(HstsPolicy::new(false, false), Ok(HstsPolicy::default()));
}
