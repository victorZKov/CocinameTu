//! Envío de las peticiones de los buzones. El motor construye rutas y cabeceras; quien envía solo
//! distingue si la petición ha podido llegar al servidor.

use std::future::Future;
use std::time::Duration;

use crate::sharing::{http_client_with_timeout, is_allowed_server_origin, HTTP_TIMEOUT};
use crate::TauriBoundaryError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceMethod {
    Get,
    Post,
    Put,
    Delete,
}

#[derive(Debug, Clone)]
pub struct SpaceRequest {
    pub method: SpaceMethod,
    /// Ruta con su consulta, sin el origen.
    pub path: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
    /// Tamaño máximo de la respuesta.
    pub max_response_bytes: usize,
}

#[derive(Debug, Clone)]
pub struct SpaceResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// No hay respuesta del servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    /// La petición no ha salido del móvil.
    NotSent,
    /// El servidor puede haberla recibido y aplicado.
    NoAnswer,
}

pub trait SpaceTransport: Send + Sync {
    fn send(
        &self,
        base_url: &str,
        request: SpaceRequest,
    ) -> impl Future<Output = Result<SpaceResponse, TransportError>> + Send;
}

pub struct HttpSpaceTransport {
    client: reqwest::Client,
}

impl HttpSpaceTransport {
    pub fn new() -> Result<Self, TauriBoundaryError> {
        Self::with_timeout(HTTP_TIMEOUT)
    }

    pub fn with_timeout(timeout: Duration) -> Result<Self, TauriBoundaryError> {
        Ok(Self {
            client: http_client_with_timeout(timeout)?,
        })
    }
}

impl SpaceTransport for HttpSpaceTransport {
    async fn send(
        &self,
        base_url: &str,
        request: SpaceRequest,
    ) -> Result<SpaceResponse, TransportError> {
        if !is_allowed_server_origin(base_url) {
            return Err(TransportError::NotSent);
        }
        let method = match request.method {
            SpaceMethod::Get => reqwest::Method::GET,
            SpaceMethod::Post => reqwest::Method::POST,
            SpaceMethod::Put => reqwest::Method::PUT,
            SpaceMethod::Delete => reqwest::Method::DELETE,
        };
        let mut builder = self
            .client
            .request(method, format!("{base_url}{}", request.path))
            .header("content-type", "application/octet-stream")
            .body(request.body);
        for (name, value) in request.headers {
            builder = builder.header(name, value);
        }
        let mut response = builder.send().await.map_err(|err| {
            if err.is_connect() || err.is_builder() {
                TransportError::NotSent
            } else {
                TransportError::NoAnswer
            }
        })?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| TransportError::NoAnswer)?
        {
            if body.len().saturating_add(chunk.len()) > request.max_response_bytes {
                return Err(TransportError::NoAnswer);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(SpaceResponse { status, body })
    }
}
