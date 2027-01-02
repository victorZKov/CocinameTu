use std::path::{Component, Path, PathBuf};

use axum::extract::rejection::PathRejection;
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use thiserror::Error;

use crate::{current_unix_seconds, is_safe_identifier, json_error, run_storage, RelayAppState};

/// Título OpenGraph genérico de un enlace compartido (`SHARING_SPEC.md` §3 Canal A). Es el que ven
/// WhatsApp o Telegram salvo que el emisor haya activado `public_hint_title`.
pub const GENERIC_SHARE_OG_TITLE: &str = "Te han enviado una receta";
/// Descripción OpenGraph genérica; nunca contiene datos de la receta.
pub const GENERIC_SHARE_OG_DESCRIPTION: &str =
    "Ábrela para verla y cocinarla paso a paso. Solo puede leerla quien tiene este enlace.";
/// Vista previa de un enlace de invitación a un buzón compartido. Es la misma para todos.
pub const SPACE_OG_TITLE: &str = "Te han invitado a un buzón de recetas";
pub const SPACE_OG_DESCRIPTION: &str =
    "Abre el enlace en CocinameTu para pedir la entrada y ver las recetas del buzón.";
/// Valor de `og:site_name`.
pub const SHARE_OG_SITE_NAME: &str = "CocinameTu";

/// Comprueba que `path` es un directorio que contiene `index.html` (la web compilada).
pub fn validate_static_dir(path: &Path) -> Result<(), String> {
    if !path.is_dir() || !path.join("index.html").is_file() {
        return Err(format!(
            "RELAY_STATIC_DIR no es una carpeta con index.html: {}",
            path.display()
        ));
    }
    Ok(())
}

/// Directivas opcionales de `Strict-Transport-Security`. El servidor envía siempre
/// `max-age=31536000`; `includeSubDomains` y `preload` afectan a todo el dominio de quien
/// despliega, así que solo se añaden si la configuración lo pide
/// (`RELAY_HSTS_INCLUDE_SUBDOMAINS`, `RELAY_HSTS_PRELOAD`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HstsPolicy {
    include_subdomains: bool,
    preload: bool,
}

/// Combinación de directivas de HSTS que el servidor no acepta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum HstsPolicyError {
    /// La lista de precarga de los navegadores exige `includeSubDomains`.
    #[error(
        "RELAY_HSTS_PRELOAD necesita RELAY_HSTS_INCLUDE_SUBDOMAINS: la lista de precarga de HSTS solo admite dominios que incluyen sus subdominios"
    )]
    PreloadWithoutSubdomains,
}

impl HstsPolicy {
    /// Valida la combinación pedida. `preload` sin `include_subdomains` se rechaza.
    pub fn new(include_subdomains: bool, preload: bool) -> Result<Self, HstsPolicyError> {
        if preload && !include_subdomains {
            return Err(HstsPolicyError::PreloadWithoutSubdomains);
        }
        Ok(Self {
            include_subdomains,
            preload,
        })
    }

    /// Valor de la cabecera `Strict-Transport-Security`.
    pub fn header_value(self) -> HeaderValue {
        HeaderValue::from_static(match (self.include_subdomains, self.preload) {
            (true, true) => "max-age=31536000; includeSubDomains; preload",
            (true, false) => "max-age=31536000; includeSubDomains",
            (false, _) => "max-age=31536000",
        })
    }
}

/// Cabeceras estrictas de seguridad para servir `cocinametu.es` (`CSP`, `COOP/COEP`, `CORP`, `HSTS`, `nosniff`, `DENY`).
pub async fn security_headers_middleware(
    State(state): State<RelayAppState>,
    request: Request,
    next: Next,
) -> Response {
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
        state.hsts_policy.header_value(),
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

/// `true` si las cabeceras que fija el navegador demuestran que la petición sale de una página
/// del propio sitio.
///
/// `Sec-Fetch-Site` y `Origin` las escribe el navegador y el código de una página no puede
/// cambiarlas. Se exige `Sec-Fetch-Site: same-origin` o, si el navegador no la envía, un `Origin`
/// cuyo host coincide con el `Host` de la petición. Cuando llegan las dos, deben cumplirse las dos.
pub fn is_same_origin_request(
    headers: &header::HeaderMap,
    request_authority: Option<&str>,
) -> bool {
    let header_text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());

    let origin_matches = header_text("origin").map(|origin| {
        let origin_host = origin
            .split_once("://")
            .map(|(_, rest)| rest.trim_end_matches('/'));
        let host = header_text("host").or(request_authority);
        matches!(
            (origin_host, host),
            (Some(origin_host), Some(host)) if origin_host.eq_ignore_ascii_case(host)
        )
    });

    match (header_text("sec-fetch-site"), origin_matches) {
        (Some(site), None) => site == "same-origin",
        (Some(site), Some(origin_ok)) => site == "same-origin" && origin_ok,
        (None, Some(origin_ok)) => origin_ok,
        (None, None) => false,
    }
}

/// `POST /v1/web/logout` — Cierre de sesión de la web: responde con `Clear-Site-Data` para que el
/// navegador borre lo que el sitio guarda en él.
///
/// El navegador aplica esa cabecera a cualquier respuesta del origen, también a la de un formulario
/// enviado desde otro sitio, así que solo se envía a peticiones que salen del propio sitio
/// ([`is_same_origin_request`]). El resto recibe `403` sin la cabecera.
pub async fn handle_web_logout(request: Request) -> Response {
    let authority = request.uri().authority().map(|a| a.as_str().to_string());
    if !is_same_origin_request(request.headers(), authority.as_deref()) {
        return json_error(
            StatusCode::FORBIDDEN,
            "cross_site_logout_rejected",
            "el cierre de sesión solo se acepta desde la propia web",
        );
    }
    (
        StatusCode::NO_CONTENT,
        [("clear-site-data", "\"cookies\", \"storage\", \"cache\"")],
    )
        .into_response()
}

/// `GET /s/{id}` — Página de aterrizaje de un enlace compartido con etiquetas OpenGraph.
///
/// Sirve el `index.html` de la SPA (o un HTML mínimo si no hay `static_dir`) con las etiquetas inyectadas
/// en `<head>`. `og:title` solo muestra el nombre del plato si el emisor envió `public_hint_title` al subir
/// el enlace; en cualquier otro caso (sin hint, id inexistente, enlace caducado o error del almacén) se usa
/// [`GENERIC_SHARE_OG_TITLE`], de modo que la respuesta no revela si un id existe.
///
/// Si el id no se puede decodificar se responde `400` con la misma página, que explica en castellano
/// que el enlace no es válido, en vez del texto en inglés del extractor.
pub async fn handle_share_landing(
    State(state): State<RelayAppState>,
    share_path: Result<AxumPath<String>, PathRejection>,
) -> Response {
    let (status, share_id) = match share_path {
        Ok(AxumPath(share_id)) => (StatusCode::OK, share_id),
        Err(_) => (StatusCode::BAD_REQUEST, String::new()),
    };
    let hint_title = if is_safe_identifier(&share_id) {
        let now_unix = current_unix_seconds();
        run_storage(&state, move |storage| {
            storage.get_share_meta(&share_id, now_unix)
        })
        .await
        .ok()
        .flatten()
        .and_then(|meta| meta.public_hint_title)
    } else {
        None
    };

    let tags = build_open_graph_tags(hint_title.as_deref().unwrap_or(GENERIC_SHARE_OG_TITLE));
    landing_page(
        &state,
        status,
        &tags,
        "Abre este enlace completo en CocinameTu para ver la receta.",
    )
    .await
}

/// `GET /b/{id}` — Página de un enlace de invitación a un buzón compartido.
///
/// No consulta el buzón: la página es igual exista o no, y el secreto del enlace va detrás de `#`,
/// que el navegador no envía.
pub async fn handle_space_landing(
    State(state): State<RelayAppState>,
    space_path: Result<AxumPath<String>, PathRejection>,
) -> Response {
    let status = if space_path.is_ok() {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    landing_page(
        &state,
        status,
        &open_graph_tags(SPACE_OG_TITLE, SPACE_OG_DESCRIPTION),
        "Abre este enlace completo en CocinameTu para pedir la entrada en el buzón.",
    )
    .await
}

/// `index.html` de la web con `tags` en `<head>`, o una página mínima si no hay web compilada.
async fn landing_page(
    state: &RelayAppState,
    status: StatusCode,
    tags: &str,
    fallback_text: &str,
) -> Response {
    let index_html = match state.static_dir {
        Some(ref root_dir) => tokio::fs::read_to_string(root_dir.join("index.html"))
            .await
            .ok(),
        None => None,
    };
    let html = match index_html {
        Some(index) => inject_into_head(&index, tags),
        None => minimal_landing_html(tags, fallback_text),
    };

    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        html,
    )
        .into_response()
}

/// Construye las etiquetas OpenGraph de un enlace compartido con el título ya escapado para HTML.
pub fn build_open_graph_tags(og_title: &str) -> String {
    open_graph_tags(og_title, GENERIC_SHARE_OG_DESCRIPTION)
}

fn open_graph_tags(og_title: &str, og_description: &str) -> String {
    format!(
        concat!(
            "<meta property=\"og:type\" content=\"website\">",
            "<meta property=\"og:site_name\" content=\"{site}\">",
            "<meta property=\"og:title\" content=\"{title}\">",
            "<meta property=\"og:description\" content=\"{description}\">",
            "<meta name=\"twitter:card\" content=\"summary\">",
        ),
        site = escape_html_attribute(SHARE_OG_SITE_NAME),
        title = escape_html_attribute(og_title),
        description = escape_html_attribute(og_description),
    )
}

/// Escapa un texto para usarlo dentro de un atributo HTML entre comillas dobles.
pub fn escape_html_attribute(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Inserta `tags` justo después de la etiqueta de apertura `<head>` para que precedan a cualquier otra
/// etiqueta OpenGraph que traiga el documento. Si el documento no tiene `<head>`, las inserta antes de
/// `</head>`, después de `<html …>` o, como último recurso, al principio.
fn inject_into_head(html: &str, tags: &str) -> String {
    // `to_ascii_lowercase` no cambia la longitud en bytes, así que los índices valen para `html`.
    let lower = html.to_ascii_lowercase();
    let insert_at = lower
        .find("<head>")
        .map(|pos| pos + "<head>".len())
        .or_else(|| {
            lower
                .find("<head ")
                .and_then(|start| lower[start..].find('>').map(|end| start + end + 1))
        })
        .or_else(|| lower.find("</head>"))
        .or_else(|| {
            lower
                .find("<html")
                .and_then(|start| lower[start..].find('>').map(|end| start + end + 1))
        })
        .unwrap_or(0);

    let mut out = String::with_capacity(html.len() + tags.len());
    out.push_str(&html[..insert_at]);
    out.push_str(tags);
    out.push_str(&html[insert_at..]);
    out
}

fn minimal_landing_html(tags: &str, text: &str) -> String {
    format!(
        concat!(
            "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\">",
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
            "<title>CocinameTu</title>{tags}</head>",
            "<body><p>{text}</p></body></html>",
        ),
        tags = tags,
        text = text
    )
}

/// Sirve el bundle estático de `apps/web-pwa/dist` (si `static_dir` está configurado) con fallback SPA seguro
/// para `/`, `/app` y `/m/{box_id}` (`/s/{id}` y `/b/{id}` tienen su propia página).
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

    // Una descarga que falta debe fallar: con la portada, el móvil guardaría HTML con nombre de aplicación.
    if req_path.starts_with("/descargas/") {
        return json_error(
            StatusCode::NOT_FOUND,
            "download_not_found",
            "descarga no disponible",
        );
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
    // Apple pide este archivo sin extensión y como JSON.
    if path.ends_with(".well-known/apple-app-site-association") {
        return "application/json";
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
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
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAGS: &str = "<meta property=\"og:title\" content=\"x\">";

    #[test]
    fn tags_go_right_after_the_opening_head_tag() {
        assert_eq!(
            inject_into_head("<html><head><title>t</title></head></html>", TAGS),
            format!("<html><head>{TAGS}<title>t</title></head></html>")
        );
        // Etiqueta con atributos y en mayúsculas.
        assert_eq!(
            inject_into_head("<HTML><HEAD prefix=\"og: https://ogp.me/ns#\"><TITLE>t</TITLE></HEAD></HTML>", TAGS),
            format!("<HTML><HEAD prefix=\"og: https://ogp.me/ns#\">{TAGS}<TITLE>t</TITLE></HEAD></HTML>")
        );
        // `<header>` del cuerpo no se confunde con `<head>`.
        assert_eq!(
            inject_into_head(
                "<html><head></head><body><header>h</header></body></html>",
                TAGS
            ),
            format!("<html><head>{TAGS}</head><body><header>h</header></body></html>")
        );
    }

    #[test]
    fn documents_without_head_still_get_the_tags() {
        assert_eq!(
            inject_into_head(
                "<!doctype html><html lang=\"es\"><title>t</title></html>",
                TAGS
            ),
            format!("<!doctype html><html lang=\"es\">{TAGS}<title>t</title></html>")
        );
        assert_eq!(inject_into_head("ñandú", TAGS), format!("{TAGS}ñandú"));
    }

    #[test]
    fn og_title_is_escaped_for_html_attributes() {
        let tags = build_open_graph_tags("Tarta \"de\" <b>casa</b> & 'co'");
        assert!(tags.contains(
            "<meta property=\"og:title\" content=\"Tarta &quot;de&quot; &lt;b&gt;casa&lt;/b&gt; &amp; &#39;co&#39;\">"
        ));
        assert!(!tags.contains("<b>"));
    }

    #[test]
    fn static_dir_without_index_html_is_rejected() {
        let base = std::env::temp_dir().join(format!(
            "cocinametu_static_dir_test_{}",
            recetario_domain::new_uuid_v7()
        ));
        let missing = base.join("no-existe");
        assert!(validate_static_dir(&missing).is_err());

        std::fs::create_dir_all(&base).expect("crear base temporal");
        let file_instead_of_dir = base.join("soy_un_fichero");
        std::fs::write(&file_instead_of_dir, b"hola").expect("escribir fichero");
        assert!(validate_static_dir(&file_instead_of_dir).is_err());

        let empty_dir = base.join("vacio");
        std::fs::create_dir_all(&empty_dir).expect("crear dir vacío");
        assert!(validate_static_dir(&empty_dir).is_err());

        let valid_dir = base.join("dist");
        std::fs::create_dir_all(&valid_dir).expect("crear dir válido");
        std::fs::write(valid_dir.join("index.html"), b"<!doctype html>")
            .expect("escribir index.html");
        assert!(validate_static_dir(&valid_dir).is_ok());

        let _ = std::fs::remove_dir_all(&base);
    }
}
