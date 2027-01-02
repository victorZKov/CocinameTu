//! Rutas HTTP de los buzones compartidos (`/v1/spaces`, `BUZONES_SPEC.md` §5).
//!
//! Aquí solo se leen las peticiones y se traducen los errores: los permisos y los topes se comprueban
//! en [`crate::spaces_storage`], en la misma transacción que guarda el cambio.

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, FromRequest, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put, MethodRouter};
use axum::{Json, Router};
use recetario_crypto::decode_base64url;
use recetario_crypto::space_wire::{
    decode_space_recipe_body, CreateSpaceRequest, JoinRequestsResponse, JoinStatus,
    JoinStatusResponse, PutJoinRequest, PutSpaceRecipeResponse, SpaceInviteResponse,
    SpaceSeqResponse, SPACE_INVITE_HEADER, SPACE_MEMBER_HEADER, SPACE_TOKEN_HEADER,
};
use recetario_crypto::spaces::{is_space_id, SignedSpaceEvent};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::spaces_storage::{
    ChangesPage, MemberCredentials, RoomCheck, SpaceStorage, SpaceStoreError,
    DEFAULT_SPACE_PAGE_SIZE,
};
use crate::storage::{current_unix_seconds, StorageError};
use crate::{
    json_error, parse_secret_hash, request_client_ip, run_storage, storage_error_response,
    RelayAppState,
};

/// Tamaño máximo de un apunte. El mayor es el alta en un buzón con miles de épocas, que lleva todas
/// las claves.
pub const MAX_SPACE_EVENT_BYTES: usize = 512 * 1024;
/// Tamaño máximo del cuerpo de una petición de entrada.
pub const MAX_SPACE_REQUEST_BYTES: usize = 16 * 1024;
/// Tamaño máximo de la cabecera firmada de una receta.
pub const MAX_SPACE_RECIPE_HEADER_BYTES: usize = 16 * 1024;

const TOKEN_BYTES: usize = 32;

/// Rutas de los buzones compartidos. `upload_limit` es el límite de subidas por IP.
pub(crate) fn routes<L>(state: &RelayAppState, upload_limit: L) -> Router<RelayAppState>
where
    L: tower::Layer<axum::routing::Route> + Clone + Send + Sync + 'static,
    L::Service:
        tower::Service<Request, Error = std::convert::Infallible> + Clone + Send + Sync + 'static,
    <L::Service as tower::Service<Request>>::Response: IntoResponse + 'static,
    <L::Service as tower::Service<Request>>::Future: Send + 'static,
{
    let upload = |route: MethodRouter<RelayAppState>, max_bytes: usize| {
        route
            .layer(DefaultBodyLimit::max(max_bytes))
            .layer(upload_limit.clone())
    };
    // Va por dentro del límite de subidas: lo que aquel rechaza no gasta un intento del día.
    let creation_limit = middleware::from_fn_with_state(state.clone(), creation_limit_middleware);
    Router::new()
        .route(
            "/v1/spaces",
            upload(
                post(handle_create).layer(creation_limit),
                MAX_SPACE_EVENT_BYTES,
            ),
        )
        .route("/v1/spaces/{id}/invite", get(handle_invite))
        .route("/v1/spaces/{id}/requests", get(handle_list_requests))
        .route(
            "/v1/spaces/{id}/requests/{member_id}",
            upload(put(handle_put_request), MAX_SPACE_REQUEST_BYTES)
                .get(handle_request_status)
                .delete(handle_delete_request),
        )
        .route(
            "/v1/spaces/{id}/events",
            upload(post(handle_post_event), MAX_SPACE_EVENT_BYTES),
        )
        .route("/v1/spaces/{id}/changes", get(handle_changes))
        // Una receta cabe en el límite de cuerpo general, que es el del contenido más 64 KiB.
        .route(
            "/v1/spaces/{id}/recipes/{recipe_id}",
            put(handle_put_recipe).layer(upload_limit.clone()),
        )
        .route(
            "/v1/spaces/{id}/recipes/{recipe_id}/blob",
            get(handle_recipe_blob),
        )
}

/// Devuelve `429` antes de leer el cuerpo si la dirección ha agotado los buzones que puede crear al día.
async fn creation_limit_middleware(
    State(state): State<RelayAppState>,
    request: Request,
    next: Next,
) -> Response {
    let client_ip = request_client_ip(&state, &request);
    if !state.space_creation_limiter.check_allowed(client_ip.0) {
        return json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "space_create_rate_limited",
            "se han creado demasiados buzones desde esta dirección IP; inténtalo mañana",
        );
    }
    next.run(request).await
}

/// Error de una ruta de buzones: el del almacén o una petición mal formada.
enum ApiError {
    Store(SpaceStoreError),
    BadRequest(&'static str, String),
    TooLarge(&'static str, String),
}

impl<E: Into<SpaceStoreError>> From<E> for ApiError {
    fn from(err: E) -> Self {
        Self::Store(err.into())
    }
}

type ApiResult = Result<Response, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let err = match self {
            Self::BadRequest(code, detail) => {
                return json_error(StatusCode::BAD_REQUEST, code, detail);
            }
            Self::TooLarge(code, detail) => {
                return json_error(StatusCode::PAYLOAD_TOO_LARGE, code, detail);
            }
            Self::Store(SpaceStoreError::Storage(err)) => return storage_error_response(&err),
            Self::Store(err) => err,
        };
        let full = StatusCode::INSUFFICIENT_STORAGE;
        let (status, code) = match &err {
            SpaceStoreError::Storage(_) => (StatusCode::INTERNAL_SERVER_ERROR, "storage_error"),
            SpaceStoreError::AccessDenied => (StatusCode::FORBIDDEN, "space_access_denied"),
            SpaceStoreError::NotActive => (StatusCode::FORBIDDEN, "space_member_inactive"),
            SpaceStoreError::NotAllowed => (StatusCode::FORBIDDEN, "space_not_allowed"),
            SpaceStoreError::SignerMismatch => (StatusCode::FORBIDDEN, "space_signer_mismatch"),
            SpaceStoreError::Closed => (StatusCode::GONE, "space_closed"),
            SpaceStoreError::Conflict => (StatusCode::CONFLICT, "space_conflict"),
            SpaceStoreError::EpochOutdated => (StatusCode::CONFLICT, "space_epoch_outdated"),
            SpaceStoreError::LastAdmin => (StatusCode::CONFLICT, "space_last_admin"),
            SpaceStoreError::RecipeRetired => (StatusCode::CONFLICT, "space_recipe_retired"),
            SpaceStoreError::AlreadyExists => (StatusCode::CONFLICT, "space_already_exists"),
            SpaceStoreError::InvalidEvent(_) => (StatusCode::BAD_REQUEST, "space_event_invalid"),
            SpaceStoreError::InvalidRecipe(_) => (StatusCode::BAD_REQUEST, "space_recipe_invalid"),
            SpaceStoreError::InviteNotFound => (StatusCode::NOT_FOUND, "invite_not_found"),
            SpaceStoreError::RequestNotFound => (StatusCode::NOT_FOUND, "space_request_not_found"),
            SpaceStoreError::RequestConflict => (StatusCode::CONFLICT, "space_request_conflict"),
            SpaceStoreError::RequestRejected => (StatusCode::CONFLICT, "space_request_rejected"),
            SpaceStoreError::BlobNotFound => (StatusCode::NOT_FOUND, "space_blob_not_found"),
            SpaceStoreError::SpaceLimit(_) => (full, "space_limit_reached"),
            SpaceStoreError::MembersFull(_) => (full, "space_members_full"),
            SpaceStoreError::RecipesFull(_) => (full, "space_recipes_full"),
            SpaceStoreError::SpaceFull(_) => (full, "space_full"),
            SpaceStoreError::RequestsFull(_) => (full, "space_requests_full"),
            SpaceStoreError::EventsFull => (full, "space_events_full"),
            SpaceStoreError::StorageFull => (full, "space_storage_full"),
        };
        json_error(status, code, err.to_string())
    }
}

/// Cuerpo de una petición. Si es demasiado grande, el error lleva el mismo formato que los demás.
struct Body(Bytes);

impl<S: Send + Sync> FromRequest<S> for Body {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        Bytes::from_request(request, state)
            .await
            .map(Self)
            .map_err(|rejection: BytesRejection| {
                if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    ApiError::TooLarge(
                        "space_body_too_large",
                        "el envío supera el tamaño máximo".to_string(),
                    )
                } else {
                    ApiError::BadRequest(
                        "invalid_body",
                        "no se pudo leer el envío completo".to_string(),
                    )
                }
            })
    }
}

impl Body {
    fn json<T: DeserializeOwned>(&self) -> Result<T, ApiError> {
        serde_json::from_slice(&self.0)
            .map_err(|err| ApiError::BadRequest("invalid_json", err.to_string()))
    }
}

/// Ejecuta una operación del almacén de buzones fuera del runtime asíncrono.
async fn run<T, F>(state: &RelayAppState, operation: F) -> Result<T, SpaceStoreError>
where
    T: Send + 'static,
    F: FnOnce(&SpaceStorage, i64, RoomCheck<'_>) -> Result<T, SpaceStoreError> + Send + 'static,
{
    run_storage(state, move |storage| {
        let now_unix = current_unix_seconds();
        let room =
            |bytes: u64| -> Result<(), StorageError> { storage.ensure_room(bytes, now_unix) };
        Ok(operation(storage.spaces(), now_unix, &room))
    })
    .await?
}

fn token_header(headers: &HeaderMap, name: &str) -> Option<Vec<u8>> {
    let token = decode_base64url(headers.get(name)?.to_str().ok()?).ok()?;
    (token.len() == TOKEN_BYTES).then_some(token)
}

/// Miembro y token de las cabeceras. Si faltan o están mal, el error es el mismo que con un buzón
/// que no existe.
fn credentials(headers: &HeaderMap) -> Result<MemberCredentials, SpaceStoreError> {
    let member_id = headers
        .get(SPACE_MEMBER_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|id| is_space_id(id))
        .ok_or(SpaceStoreError::AccessDenied)?;
    Ok(MemberCredentials {
        member_id: member_id.to_string(),
        token: token_header(headers, SPACE_TOKEN_HEADER).ok_or(SpaceStoreError::AccessDenied)?,
    })
}

fn invite_token(headers: &HeaderMap) -> Result<Vec<u8>, SpaceStoreError> {
    token_header(headers, SPACE_INVITE_HEADER).ok_or(SpaceStoreError::InviteNotFound)
}

/// Quien pregunta por su propia petición: el identificador va en la ruta.
fn requester(headers: &HeaderMap, member_id: String) -> Result<MemberCredentials, SpaceStoreError> {
    Ok(MemberCredentials {
        member_id,
        token: token_header(headers, SPACE_TOKEN_HEADER).ok_or(SpaceStoreError::RequestNotFound)?,
    })
}

fn checked_id(id: String) -> Result<String, ApiError> {
    if is_space_id(&id) {
        Ok(id)
    } else {
        Err(ApiError::BadRequest(
            "invalid_id",
            "identificador no válido".to_string(),
        ))
    }
}

/// `POST /v1/spaces` — Crea un buzón con su primer apunte.
async fn handle_create(State(state): State<RelayAppState>, body: Body) -> ApiResult {
    let request: CreateSpaceRequest = body.json()?;
    let seq = run(&state, move |spaces, now_unix, room| {
        spaces.found(&request.genesis, now_unix, room)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(SpaceSeqResponse { seq })).into_response())
}

/// `GET /v1/spaces/{id}/invite` — `InviteInfo` cifrado de la invitación vigente.
async fn handle_invite(
    State(state): State<RelayAppState>,
    AxumPath(space_id): AxumPath<String>,
    headers: HeaderMap,
) -> ApiResult {
    let token = invite_token(&headers)?;
    let info_b64 = run(&state, move |spaces, _, _| {
        spaces.invite_info(&space_id, &token)
    })
    .await?;
    Ok(Json(SpaceInviteResponse { info_b64 }).into_response())
}

/// `PUT /v1/spaces/{id}/requests/{miembro}` — Pide entrar.
async fn handle_put_request(
    State(state): State<RelayAppState>,
    AxumPath((space_id, member_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult {
    let token = invite_token(&headers)?;
    let member_id = checked_id(member_id)?;
    let request: PutJoinRequest = body.json()?;
    let Some(token_hash) = parse_secret_hash(&request.access_token_hash_b64) else {
        return Err(ApiError::BadRequest(
            "invalid_access_token_hash",
            "access_token_hash_b64 debe ser el base64url de 32 bytes".to_string(),
        ));
    };
    if request.sealed_b64.is_empty() || decode_base64url(&request.sealed_b64).is_err() {
        return Err(ApiError::BadRequest(
            "invalid_base64url",
            "sealed_b64 no es base64url válido".to_string(),
        ));
    }
    run(&state, move |spaces, now_unix, room| {
        spaces.put_request(
            &space_id,
            &token,
            &member_id,
            token_hash,
            &request.sealed_b64,
            now_unix,
            room,
        )
    })
    .await?;
    Ok(Json(JoinStatusResponse {
        status: JoinStatus::Waiting,
    })
    .into_response())
}

/// `GET /v1/spaces/{id}/requests/{miembro}` — Situación de la petición de quien pregunta.
async fn handle_request_status(
    State(state): State<RelayAppState>,
    AxumPath((space_id, member_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> ApiResult {
    let who = requester(&headers, member_id)?;
    let status = run(&state, move |spaces, now_unix, _| {
        spaces.request_status(&space_id, &who, now_unix)
    })
    .await?;
    Ok(Json(JoinStatusResponse { status }).into_response())
}

/// `GET /v1/spaces/{id}/requests` — Peticiones sin contestar, para una persona encargada.
async fn handle_list_requests(
    State(state): State<RelayAppState>,
    AxumPath(space_id): AxumPath<String>,
    headers: HeaderMap,
) -> ApiResult {
    let who = credentials(&headers)?;
    let requests = run(&state, move |spaces, now_unix, _| {
        spaces.list_requests(&space_id, &who, now_unix)
    })
    .await?;
    Ok(Json(JoinRequestsResponse { requests }).into_response())
}

/// `DELETE /v1/spaces/{id}/requests/{miembro}` — Retira la petición quien la hizo (sin
/// `x-space-member`, o con su propio identificador), o no la acepta una persona encargada.
async fn handle_delete_request(
    State(state): State<RelayAppState>,
    AxumPath((space_id, member_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> ApiResult {
    let own = headers
        .get(SPACE_MEMBER_HEADER)
        .is_none_or(|value| value.as_bytes() == member_id.as_bytes());
    if own {
        let who = requester(&headers, member_id)?;
        run(&state, move |spaces, now_unix, _| {
            spaces.withdraw_request(&space_id, &who, now_unix)
        })
        .await?;
    } else {
        let who = credentials(&headers)?;
        run(&state, move |spaces, now_unix, _| {
            spaces.reject_request(&space_id, &who, &member_id, now_unix)
        })
        .await?;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `POST /v1/spaces/{id}/events` — Añade un apunte al registro.
async fn handle_post_event(
    State(state): State<RelayAppState>,
    AxumPath(space_id): AxumPath<String>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult {
    let who = credentials(&headers)?;
    let event: SignedSpaceEvent = body.json()?;
    let seq = run(&state, move |spaces, now_unix, room| {
        spaces.append_event(&space_id, &who, &event, now_unix, room)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(SpaceSeqResponse { seq })).into_response())
}

#[derive(Debug, Deserialize)]
struct ChangesQuery {
    #[serde(default)]
    events_after: u64,
    #[serde(default)]
    recipes_after: u64,
    limit: Option<usize>,
}

fn invalid_query(rejection: QueryRejection) -> ApiError {
    ApiError::BadRequest("invalid_query", rejection.body_text())
}

/// `GET /v1/spaces/{id}/changes` — Apuntes y recetas que han cambiado desde los cursores.
async fn handle_changes(
    State(state): State<RelayAppState>,
    AxumPath(space_id): AxumPath<String>,
    query: Result<Query<ChangesQuery>, QueryRejection>,
    headers: HeaderMap,
) -> ApiResult {
    let who = credentials(&headers)?;
    let Query(query) = query.map_err(invalid_query)?;
    let page = ChangesPage {
        events_after: query.events_after,
        recipes_after: query.recipes_after,
        limit: query.limit.unwrap_or(DEFAULT_SPACE_PAGE_SIZE),
    };
    let changes = run(&state, move |spaces, now_unix, _| {
        spaces.changes(&space_id, &who, page, now_unix)
    })
    .await?;
    Ok(Json(changes).into_response())
}

/// `PUT /v1/spaces/{id}/recipes/{receta}` — Sube una versión de una receta o su retirada.
async fn handle_put_recipe(
    State(state): State<RelayAppState>,
    AxumPath((space_id, recipe_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult {
    let who = credentials(&headers)?;
    let recipe_id = checked_id(recipe_id)?;
    let (recipe, blob) = decode_space_recipe_body(&body.0)
        .map_err(|err| SpaceStoreError::InvalidRecipe(err.to_string()))?;
    let header_bytes = body.0.len().saturating_sub(blob.len());
    if blob.len() > state.max_blob_bytes || header_bytes > MAX_SPACE_RECIPE_HEADER_BYTES {
        return Err(ApiError::TooLarge(
            "space_recipe_too_large",
            format!(
                "la receta supera el límite de {} bytes",
                state.max_blob_bytes
            ),
        ));
    }
    let blob = body.0.slice_ref(blob);
    let change = run(&state, move |spaces, _, room| {
        spaces.put_recipe(&space_id, &who, &recipe_id, &recipe, &blob, room)
    })
    .await?;
    Ok(Json(PutSpaceRecipeResponse { change }).into_response())
}

#[derive(Debug, Deserialize)]
struct BlobQuery {
    version: Option<u64>,
}

/// `GET /v1/spaces/{id}/recipes/{receta}/blob` — Contenido cifrado de la versión vigente.
async fn handle_recipe_blob(
    State(state): State<RelayAppState>,
    AxumPath((space_id, recipe_id)): AxumPath<(String, String)>,
    query: Result<Query<BlobQuery>, QueryRejection>,
    headers: HeaderMap,
) -> ApiResult {
    let who = credentials(&headers)?;
    let Query(query) = query.map_err(invalid_query)?;
    let blob = run(&state, move |spaces, _, _| {
        spaces.recipe_blob(&space_id, &who, &recipe_id, query.version)
    })
    .await?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/octet-stream")],
        blob,
    )
        .into_response())
}
