//! `POST /v1/web/logout` solo envía `Clear-Site-Data` a peticiones que salen de la propia web.
//!
//! El navegador aplica esa cabecera a cualquier respuesta del origen. Sin esta comprobación, un
//! formulario de otro sitio podría borrar las recetas guardadas en el navegador de quien lo visita.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use recetario_relay_server::{build_relay_router, RelayAppState};
use tower::ServiceExt;

async fn logout(headers: &[(&str, &str)]) -> (StatusCode, Option<String>) {
    let app = build_relay_router(RelayAppState::new_in_memory());
    let mut request = Request::builder().method("POST").uri("/v1/web/logout");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app
        .oneshot(request.body(Body::empty()).expect("petición"))
        .await
        .expect("respuesta");
    let clear_site_data = response
        .headers()
        .get("clear-site-data")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    (response.status(), clear_site_data)
}

#[tokio::test]
async fn logout_from_same_origin_sends_clear_site_data() {
    for headers in [
        // Lo que envía un navegador actual en un `fetch` de la propia página.
        vec![
            ("host", "cocinametu.es"),
            ("origin", "https://cocinametu.es"),
            ("sec-fetch-site", "same-origin"),
        ],
        // Navegador que no envía `Sec-Fetch-Site`: basta un `Origin` propio.
        vec![
            ("host", "cocinametu.es"),
            ("origin", "https://cocinametu.es"),
        ],
        // Servidor propio en otro puerto, detrás de un proxy que termina TLS.
        vec![
            ("host", "recetas.example:8443"),
            ("origin", "https://recetas.example:8443"),
            ("sec-fetch-site", "same-origin"),
        ],
        vec![("host", "cocinametu.es"), ("sec-fetch-site", "same-origin")],
    ] {
        let (status, clear_site_data) = logout(&headers).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{headers:?}");
        let value = clear_site_data.expect("cabecera Clear-Site-Data");
        assert!(value.contains("\"storage\""), "{headers:?}");
        assert!(value.contains("\"cache\""), "{headers:?}");
    }
}

#[tokio::test]
async fn logout_without_same_origin_proof_does_not_send_clear_site_data() {
    for headers in [
        // Formulario o `fetch` enviado desde otro sitio.
        vec![
            ("host", "cocinametu.es"),
            ("origin", "https://otro-sitio.example"),
            ("sec-fetch-site", "cross-site"),
        ],
        // Otro subdominio del mismo dominio.
        vec![
            ("host", "cocinametu.es"),
            ("origin", "https://blog.cocinametu.es"),
            ("sec-fetch-site", "same-site"),
        ],
        // `Origin` ajeno sin `Sec-Fetch-Site`.
        vec![
            ("host", "cocinametu.es"),
            ("origin", "https://otro-sitio.example"),
        ],
        // `Sec-Fetch-Site` correcto pero `Origin` ajeno: deben cumplirse las dos.
        vec![
            ("host", "cocinametu.es"),
            ("origin", "https://otro-sitio.example"),
            ("sec-fetch-site", "same-origin"),
        ],
        // Página con origen opaco (por ejemplo, un `iframe` aislado).
        vec![("host", "cocinametu.es"), ("origin", "null")],
        // Navegación iniciada por el usuario o petición sin ninguna de las dos cabeceras.
        vec![("host", "cocinametu.es"), ("sec-fetch-site", "none")],
        vec![("host", "cocinametu.es")],
    ] {
        let (status, clear_site_data) = logout(&headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{headers:?}");
        assert_eq!(clear_site_data, None, "{headers:?}");
    }
}
