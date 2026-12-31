use std::path::{Component, Path, PathBuf};

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::{json_error, RelayAppState};

/// Cabeceras estrictas de seguridad para servir `cocinametu.es` (`CSP`, `COOP/COEP`, `CORP`, `HSTS`, `nosniff`, `DENY`).
pub async fn security_headers_middleware(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();

    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
        ),
    );
    headers.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static("max-age=31536000; includeSubDomains; preload"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "cross-origin-embedder-policy",
        HeaderValue::from_static("require-corp"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("geolocation=(), microphone=()"),
    );

    response
}

/// Endpoint explícito de cierre de sesión Web (`Clear-Site-Data`) para purgar almacenamiento del navegador.
pub async fn handle_web_logout() -> Response {
    (
        StatusCode::NO_CONTENT,
        [("clear-site-data", "\"cookies\", \"storage\", \"cache\"")],
    )
        .into_response()
}

/// Sirve el bundle estático de `apps/web-pwa/dist` (si `static_dir` está configurado) con fallback SPA seguro
/// para `/`, `/app`, `/s/{id}` y `/m/{box_id}`.
pub async fn handle_static_or_spa_fallback(
    State(state): State<RelayAppState>,
    request: Request,
) -> Response {
    let Some(ref root_dir) = state.static_dir else {
        return json_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "ruta no encontrada (RELAY_STATIC_DIR no configurado)",
        );
    };

    let req_path = request.uri().path();
    if req_path.starts_with("/v1/") {
        return json_error(
            StatusCode::NOT_FOUND,
            "api_route_not_found",
            "endpoint API no encontrado",
        );
    }

    if let Some(candidate) = resolve_safe_static_path(root_dir, req_path) {
        if let Ok(meta) = tokio::fs::metadata(&candidate).await {
            if meta.is_file() {
                return serve_file_response(&candidate).await;
            }
        }
    }

    // Fallback SPA hacia index.html para rutas de cliente (/, /app, /s/{id}, /m/{box_id})
    let index_file = root_dir.join("index.html");
    if tokio::fs::metadata(&index_file)
        .await
        .is_ok_and(|m| m.is_file())
    {
        return serve_file_response(&index_file).await;
    }

    json_error(
        StatusCode::NOT_FOUND,
        "static_asset_not_found",
        "recurso estático no encontrado",
    )
}

fn resolve_safe_static_path(root: &Path, uri_path: &str) -> Option<PathBuf> {
    let trimmed = uri_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Some(root.join("index.html"));
    }
    let rel = Path::new(trimmed);
    let mut clean = root.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            _ => return None,
        }
    }
    Some(clean)
}

async fn serve_file_response(path: &Path) -> Response {
    let Ok(bytes) = tokio::fs::read(path).await else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "static_io_error",
            "error leyendo archivo estático",
        );
    };
    let mime = guess_mime_type(path);
    let cache_ctrl = if path.to_string_lossy().contains("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, cache_ctrl),
        ],
        bytes,
    )
        .into_response()
}

fn guess_mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "woff2" => "font/woff2",
        "svg" => "image/svg+xml",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "png" => "image/png",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}
