//! Sincronización de los buzones: registro firmado, peticiones de entrada y recetas.

use recetario_crypto::cover_data_url_from_bytes;
use recetario_crypto::space_wire::{
    encode_space_recipe_body, JoinRequestsResponse, JoinStatus, JoinStatusResponse, PutJoinRequest,
    SpaceChangesResponse, SpaceRecipeChange, SPACE_INVITE_HEADER, SPACE_MEMBER_HEADER,
    SPACE_TOKEN_HEADER,
};
use recetario_crypto::spaces::{
    EpochKeys, InviteSecret, SignedSpaceEvent, SignedSpaceRecipe, SpaceAction, SpaceError,
    SpaceEventBody, SpaceIdentity, SpaceRecipeHeader, SpaceState,
};
use recetario_db::{
    NewSpaceNotice, PendingSyncOp, SpaceContent, SpaceLogUpdate, SpaceNoticeKind, SpacePendingOp,
    SpaceRecipeRow, SpaceRow, SpaceStatus,
};
use recetario_domain::relay_protocol::{current_unix_seconds, ApiErrorBody};
use recetario_domain::{new_uuid_v7, ExtractionEngine, ShareBundleV1, SourceType};
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::cover::cover_for_space;
use super::failure::db_failure;
use super::transport::{SpaceMethod, SpaceRequest, SpaceTransport, TransportError};
use super::{
    forget_covers, read_keys, stored_requests, SpaceFailure, SpaceSyncDto, Spaces, StoredRequest,
};
use crate::sharing::MAX_SHARE_BLOB_BYTES;
use crate::{
    enqueue_sync_for_active_browsers, index_recipe_embedding, prepare_save_input, store_cover,
    CoreInner, TauriBoundaryError,
};

/// Apuntes y recetas que se piden por página.
const PAGE_SIZE: usize = 100;
const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_SMALL_RESPONSE_BYTES: usize = 1024 * 1024;
/// Veces que se repite un cambio cuando otra persona se adelanta.
const MAX_ATTEMPTS: usize = 4;

pub(super) fn to_json<V: Serialize>(value: &V) -> Result<String, SpaceFailure> {
    serde_json::to_string(value).map_err(|err| SpaceError::Malformed(err.to_string()).into())
}

fn from_json<V: DeserializeOwned>(json: &str) -> Result<V, SpaceFailure> {
    serde_json::from_str(json).map_err(|err| SpaceError::Malformed(err.to_string()).into())
}

fn parse_header(json: &str) -> Result<SpaceRecipeHeader, SpaceFailure> {
    Ok(from_json::<SignedSpaceRecipe>(json)?.parse_header()?)
}

pub(super) fn request(method: SpaceMethod, path: String) -> SpaceRequest {
    SpaceRequest {
        method,
        path,
        headers: Vec::new(),
        body: Vec::new(),
        max_response_bytes: MAX_SMALL_RESPONSE_BYTES,
    }
}

impl SpaceRequest {
    pub(super) fn with_member(mut self, identity: &SpaceIdentity) -> Self {
        self.headers
            .push((SPACE_MEMBER_HEADER, identity.member_id().to_string()));
        self.headers
            .push((SPACE_TOKEN_HEADER, identity.access_token_b64().to_string()));
        self
    }

    pub(super) fn with_invite(mut self, secret: &InviteSecret) -> Self {
        self.headers
            .push((SPACE_INVITE_HEADER, secret.token_b64().to_string()));
        self
    }

    fn with_body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }

    fn with_limit(mut self, max_response_bytes: usize) -> Self {
        self.max_response_bytes = max_response_bytes;
        self
    }
}

/// Buzón guardado con sus claves abiertas.
pub(super) struct Session {
    pub(super) row: SpaceRow,
    pub(super) identity: SpaceIdentity,
    pub(super) keys: EpochKeys,
    pub(super) state: Option<SpaceState>,
}

impl Session {
    pub(super) fn open(row: SpaceRow) -> Result<Self, SpaceFailure> {
        if !matches!(row.status, SpaceStatus::Waiting | SpaceStatus::Active) {
            return Err(SpaceError::NotAMember.into());
        }
        Ok(Self {
            identity: SpaceIdentity::from_secret_b64(&row.identity_b64)?,
            keys: read_keys(&row.keys_json)?,
            state: row.state_json.as_deref().map(from_json).transpose()?,
            row,
        })
    }

    /// Estado del registro, si esta persona ya está dentro.
    pub(super) fn active_state(&self) -> Result<&SpaceState, SpaceFailure> {
        self.state
            .as_ref()
            .filter(|_| {
                self.row.status == SpaceStatus::Active && self.row.unsent_genesis_json.is_none()
            })
            .ok_or_else(|| SpaceError::NotAMember.into())
    }
}

/// Resultado de aplicar los apuntes de una página.
struct AppliedLog {
    state: SpaceState,
    keys: EpochKeys,
    status: SpaceStatus,
    notices: Vec<NewSpaceNotice>,
    hashes: Vec<String>,
    /// Primer apunte que no se pudo aplicar. Lo anterior sí vale.
    failure: Option<SpaceFailure>,
}

fn notice(
    kind: SpaceNoticeKind,
    member: Option<(&str, &SpaceState, &EpochKeys)>,
) -> NewSpaceNotice {
    NewSpaceNotice {
        kind,
        person: member.and_then(|(id, state, keys)| state.member_name(id, keys).ok()),
        member_id: member.map(|(id, ..)| id.to_string()),
        // La hora del apunte la pone otro móvil, y un aviso antiguo se borraría sin haberse visto.
        at: current_unix_seconds(),
    }
}

/// Aviso que produce un apunte de otra persona cuando ya se estaba en el buzón.
fn notice_for(
    body: &SpaceEventBody,
    me: &str,
    state: &SpaceState,
    keys: &EpochKeys,
) -> Option<NewSpaceNotice> {
    let about = |kind, id: &str| Some(notice(kind, Some((id, state, keys))));
    match &body.action {
        SpaceAction::Admit { member, .. } => about(
            SpaceNoticeKind::MemberJoined,
            &member.keys.member_id().ok()?,
        ),
        SpaceAction::Leave {} => about(SpaceNoticeKind::MemberLeft, &body.signer),
        SpaceAction::Remove { member_id, .. } if member_id == me => {
            Some(notice(SpaceNoticeKind::Removed, None))
        }
        SpaceAction::Remove { member_id, .. } => about(SpaceNoticeKind::MemberLeft, member_id),
        SpaceAction::SetAdmin { member_id, admin } if *admin && member_id == me => {
            Some(notice(SpaceNoticeKind::BecameAdmin, None))
        }
        SpaceAction::Close {} => Some(notice(SpaceNoticeKind::Closed, None)),
        _ => None,
    }
}

/// Entrega de claves que un apunte hace a `me`.
fn grant_for<'a>(action: &'a SpaceAction, me: &str) -> Option<&'a String> {
    match action {
        SpaceAction::Admit { member, grant_b64 }
            if member.keys.member_id().is_ok_and(|id| id == me) =>
        {
            Some(grant_b64)
        }
        SpaceAction::Remove { grants, .. } | SpaceAction::Rekey { grants, .. } => grants.get(me),
        _ => None,
    }
}

/// Primer apunte de un buzón en el que se ha pedido entrar: tiene que ser el que anunciaba la
/// invitación.
fn first_state(
    session: &Session,
    event: &SignedSpaceEvent,
) -> Result<(SpaceState, SpaceEventBody), SpaceError> {
    if session.row.genesis_hash_b64.as_deref() != Some(event.hash_b64().as_str()) {
        return Err(SpaceError::BrokenChain);
    }
    let state = SpaceState::from_genesis(event)?;
    if state.space_id != session.row.space_id {
        return Err(SpaceError::BrokenChain);
    }
    Ok((state, event.parse_body()?))
}

/// Aplica los apuntes que faltan y guarda las claves de época que entregan a esta persona.
fn apply_events(
    session: &Session,
    events: &[SignedSpaceEvent],
) -> Result<Option<AppliedLog>, SpaceFailure> {
    let me = session.identity.member_id();
    let mut current = session.state.clone();
    let mut keys = session.keys.clone();
    let mut notices = Vec::new();
    let mut hashes = Vec::new();
    let mut left = false;
    let mut failure = None;

    for event in events {
        let (mut state, known_body) = match current.take() {
            Some(state) => (state, None),
            None => {
                let (state, body) = first_state(session, event)?;
                (state, Some(body))
            }
        };
        let was_active = known_body.is_none() && state.active_member(me).is_some();
        let applied = match known_body {
            Some(body) => Ok(body),
            None => match event.parse_body() {
                Ok(body) if body.seq <= state.seq => {
                    current = Some(state);
                    continue;
                }
                Ok(_) => state.apply(event),
                Err(err) => Err(err),
            },
        };
        let body = match applied {
            Ok(body) => body,
            Err(err) => {
                failure = Some(err.into());
                current = Some(state);
                break;
            }
        };
        hashes.push(event.hash_b64());
        // Una entrega ilegible no detiene el registro: lo que dependa de esa clave se queda sin abrir.
        if let Some(opened) = grant_for(&body.action, me).and_then(|grant| {
            session
                .identity
                .open_key_grant(&session.row.space_id, grant)
                .ok()
        }) {
            keys.merge(opened);
        }
        if body.signer == me {
            left |= matches!(body.action, SpaceAction::Leave {});
        } else if was_active {
            notices.extend(notice_for(&body, me, &state, &keys));
        } else if state.active_member(me).is_some() {
            notices.push(notice(SpaceNoticeKind::Admitted, None));
        }
        current = Some(state);
    }

    let Some(state) = current else {
        return Ok(None);
    };
    let status = match state.members.get(me) {
        None if state.closed => SpaceStatus::Closed,
        None => SpaceStatus::Waiting,
        Some(member) if !member.active && left => SpaceStatus::Left,
        Some(member) if !member.active => SpaceStatus::Removed,
        Some(_) if state.closed => SpaceStatus::Closed,
        Some(_) => SpaceStatus::Active,
    };
    Ok(Some(AppliedLog {
        state,
        keys,
        status,
        notices,
        hashes,
        failure,
    }))
}

/// Fila que resulta de una cabecera recibida, o `None` si ya se conocía o no es válida.
fn next_recipe_row(
    session: &Session,
    state: &SpaceState,
    stored: Option<SpaceRecipeRow>,
    change: &SpaceRecipeChange,
) -> Result<Option<SpaceRecipeRow>, SpaceFailure> {
    let json = to_json(&change.recipe)?;
    let known = stored.as_ref().and_then(|row| row.header_json.as_deref());
    if known == Some(json.as_str()) {
        return Ok(None);
    }
    let previous = known.map(parse_header).transpose()?;
    // El servidor no debería entregar cabeceras que no valen: se descartan y se sigue con el resto.
    let Ok(header) = state.verify_recipe(&change.recipe, previous.as_ref()) else {
        return Ok(None);
    };
    let mine = header.author == session.identity.member_id();
    let mut row = stored.unwrap_or_else(|| SpaceRecipeRow {
        space_id: session.row.space_id.clone(),
        space_recipe_id: header.recipe_id.clone(),
        recipe_id: None,
        mine,
        detached: false,
        author_name: state
            .member_name(&header.author, &session.keys)
            .unwrap_or_default(),
        header_json: None,
        content: SpaceContent::Stored,
        announce: false,
        pending: None,
        revision: 1,
        inflight_json: None,
        inflight_revision: 0,
    });

    let was_sent_from_here = row.inflight_json.as_deref() == Some(json.as_str());
    if was_sent_from_here && row.inflight_revision == row.revision {
        row.pending = None;
    }
    row.header_json = Some(json);
    row.inflight_json = None;
    row.content = SpaceContent::Stored;
    if header.deleted {
        row.recipe_id = None;
        row.pending = None;
        row.announce = false;
    } else if !was_sent_from_here && row.pending.is_none() {
        // También las versiones propias que este móvil no conoce, por ejemplo tras restaurar una copia
        // antigua. Con un cambio local sin enviar, se conserva el local y se envía encima.
        row.content = SpaceContent::Missing;
        row.announce = session.row.caught_up && !mine && row.recipe_id.is_none();
    }
    Ok(Some(row))
}

/// Qué hacer con un cambio pendiente.
enum NextPush {
    Nothing,
    /// Se envió antes sin respuesta: hay que mirar si el servidor la tiene.
    CheckServer,
    Send {
        header_json: String,
        body: Vec<u8>,
    },
}

impl<T: SpaceTransport> Spaces<T> {
    pub(super) fn find_session(&self, space_id: &str) -> Result<Option<Session>, SpaceFailure> {
        self.core
            .with_inner(|inner| inner.db.get_space(space_id).map_err(db_failure))?
            .map(Session::open)
            .transpose()
    }

    pub(super) fn session(&self, space_id: &str) -> Result<Session, SpaceFailure> {
        self.find_session(space_id)?
            .ok_or_else(|| SpaceError::NotAMember.into())
    }

    /// Buzón en el que se está ahora mismo, si se está.
    fn current_session(&self, space_id: &str) -> Result<Option<Session>, SpaceFailure> {
        match self.session(space_id) {
            Ok(session) => Ok(Some(session)),
            Err(SpaceFailure::Space(SpaceError::NotAMember)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub(super) async fn call(
        &self,
        base_url: &str,
        request: SpaceRequest,
    ) -> Result<Vec<u8>, SpaceFailure> {
        let response = self
            .transport
            .send(base_url, request)
            .await
            .map_err(SpaceFailure::Offline)?;
        if (200..300).contains(&response.status) {
            return Ok(response.body);
        }
        let code = serde_json::from_slice::<ApiErrorBody>(&response.body)
            .map(|body| body.error)
            .unwrap_or_default();
        Err(match code.as_str() {
            "space_conflict"
            | "space_epoch_outdated"
            | "space_recipe_retired"
            | "space_member_inactive"
            | "space_closed" => SpaceFailure::Outdated,
            _ => SpaceFailure::Refused {
                status: response.status,
                code,
            },
        })
    }

    pub(super) async fn call_json<V: DeserializeOwned>(
        &self,
        base_url: &str,
        request: SpaceRequest,
    ) -> Result<V, SpaceFailure> {
        let body = self.call(base_url, request).await?;
        // Una red wifi con página de acceso responde 200 con otra cosa.
        serde_json::from_slice(&body).map_err(|_| SpaceFailure::Offline(TransportError::NoAnswer))
    }

    /// Pone al día todos los buzones. El fallo de uno no detiene los demás.
    pub async fn sync(&self) -> Result<SpaceSyncDto, TauriBoundaryError> {
        let targets: Vec<(String, String)> = self.core.with_inner(|inner| {
            Ok(inner
                .db
                .list_spaces()
                .map_err(db_failure)?
                .into_iter()
                .filter(|row| matches!(row.status, SpaceStatus::Waiting | SpaceStatus::Active))
                .map(|row| (row.space_id, row.relay_base_url))
                .collect())
        })?;
        let mut offline = false;
        let mut trouble = None;
        let mut unreachable: Vec<String> = Vec::new();
        for (space_id, base_url) in targets {
            if unreachable.contains(&base_url) {
                continue;
            }
            match self.sync_space(&space_id).await {
                Ok(()) => {}
                Err(err) if err.is_offline() => {
                    offline = true;
                    if matches!(err, SpaceFailure::Offline(TransportError::NotSent)) {
                        unreachable.push(base_url);
                    }
                }
                Err(err) if err.is_server_trouble() => trouble = Some(err),
                Err(SpaceFailure::Local(TauriBoundaryError::StatePoisoned)) => {
                    return Err(TauriBoundaryError::StatePoisoned)
                }
                Err(err) => eprintln!("buzones: no se ha podido poner al día uno: {err}"),
            }
        }
        match trouble {
            Some(err) if !offline => Err(err.into()),
            _ => Ok(SpaceSyncDto { offline }),
        }
    }

    async fn sync_space(&self, space_id: &str) -> Result<(), SpaceFailure> {
        let mut first_failure = {
            let _gate = self.core.inner.space_gate.lock().await;
            if !self.sync_members(space_id).await? {
                return Ok(());
            }
            // Ni abrir la época nueva ni leer las peticiones impide intercambiar recetas.
            let rekeyed = self.rekey_if_needed(space_id).await;
            let requests = self.refresh_requests(space_id).await;
            rekeyed.and(requests).err()
        };
        let pushed = self.push(space_id).await;
        let downloaded = self.download_missing(space_id).await;
        for err in [pushed, downloaded].into_iter().filter_map(Result::err) {
            first_failure.get_or_insert(err);
        }
        first_failure.map_or(Ok(()), Err)
    }

    /// Termina lo que estuviera a medias y aplica el registro. Devuelve si se está dentro del buzón.
    async fn sync_members(&self, space_id: &str) -> Result<bool, SpaceFailure> {
        let Some(session) = self.current_session(space_id)? else {
            return Ok(false);
        };
        if session.row.unsent_genesis_json.is_some() {
            self.finish_creation(&session.row).await?;
        }
        if session.row.status == SpaceStatus::Waiting
            && session.state.is_none()
            && !self.is_admitted(&session).await?
        {
            return Ok(false);
        }
        self.pull(space_id).await?;
        Ok(self
            .current_session(space_id)?
            .is_some_and(|session| session.active_state().is_ok()))
    }

    // -----------------------------------------------------------------------
    // Crear y pedir la entrada
    // -----------------------------------------------------------------------

    /// Envía el primer apunte de un buzón creado aquí. El servidor admite repetirlo.
    pub(super) async fn finish_creation(&self, row: &SpaceRow) -> Result<(), SpaceFailure> {
        let Some(json) = &row.unsent_genesis_json else {
            return Ok(());
        };
        self.call(
            &row.relay_base_url,
            request(SpaceMethod::Post, "/v1/spaces".to_string())
                .with_body(json.clone().into_bytes()),
        )
        .await?;
        self.core.with_inner(|inner| {
            inner
                .db
                .confirm_space_created(&row.space_id)
                .map_err(db_failure)
        })?;
        Ok(())
    }

    fn request_path(session: &Session) -> String {
        format!(
            "/v1/spaces/{}/requests/{}",
            session.row.space_id,
            session.identity.member_id()
        )
    }

    pub(super) async fn send_join_request(&self, session: &Session) -> Result<(), SpaceFailure> {
        let secret = session
            .row
            .invite_secret_b64
            .as_deref()
            .map(InviteSecret::from_base64url)
            .transpose()?
            .ok_or(SpaceError::InvalidInvite)?;
        let body = PutJoinRequest {
            sealed_b64: secret.seal_request(
                &session.row.space_id,
                &session.identity,
                &session.row.my_name,
            )?,
            access_token_hash_b64: session.identity.public_keys().access_token_hash_b64,
        };
        self.call(
            &session.row.relay_base_url,
            request(SpaceMethod::Put, Self::request_path(session))
                .with_invite(&secret)
                .with_body(to_json(&body)?.into_bytes()),
        )
        .await?;
        Ok(())
    }

    /// Situación de la petición de entrada, o `None` si el servidor no la tiene.
    async fn join_status(&self, session: &Session) -> Result<Option<JoinStatus>, SpaceFailure> {
        let response = self
            .call_json::<JoinStatusResponse>(
                &session.row.relay_base_url,
                request(SpaceMethod::Get, Self::request_path(session))
                    .with_member(&session.identity),
            )
            .await;
        match response {
            Ok(response) => Ok(Some(response.status)),
            Err(err) if err.is_refused_with("space_request_not_found") => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Mira si la han aceptado. Si el servidor no tiene la petición, la repite; si el enlace ya no
    /// sirve, se da por no aceptada.
    async fn is_admitted(&self, session: &Session) -> Result<bool, SpaceFailure> {
        let rejected = match self.join_status(session).await? {
            Some(JoinStatus::Admitted) => return Ok(true),
            Some(JoinStatus::Waiting) => false,
            Some(JoinStatus::Rejected) => true,
            None => match self.send_join_request(session).await {
                Ok(()) => false,
                Err(err)
                    if err.is_refused_with("invite_not_found")
                        || err.is_refused_with("space_request_rejected") =>
                {
                    true
                }
                Err(err) => return Err(err),
            },
        };
        if rejected {
            self.core.with_inner(|inner| {
                inner
                    .db
                    .reject_space(&session.row.space_id, current_unix_seconds())
                    .map_err(db_failure)
            })?;
        }
        Ok(false)
    }

    /// Retira la petición de entrada. Devuelve `true` si ya la habían aceptado.
    pub(super) async fn withdraw_request(&self, session: &Session) -> Result<bool, SpaceFailure> {
        let sent = self
            .call(
                &session.row.relay_base_url,
                request(SpaceMethod::Delete, Self::request_path(session))
                    .with_member(&session.identity),
            )
            .await;
        match sent {
            Ok(_) => Ok(false),
            Err(err) if err.is_refused_with("space_request_not_found") => {
                Ok(self.join_status(session).await? == Some(JoinStatus::Admitted))
            }
            Err(err) => Err(err),
        }
    }

    // -----------------------------------------------------------------------
    // Registro
    // -----------------------------------------------------------------------

    /// Descarga y aplica los apuntes y las cabeceras de recetas que faltan. Devuelve las huellas de
    /// los apuntes aplicados.
    pub(super) async fn pull(&self, space_id: &str) -> Result<Vec<String>, SpaceFailure> {
        let mut hashes = Vec::new();
        // Termina si ha salido, lo han sacado o se ha cerrado en la página anterior.
        while let Some(session) = self.current_session(space_id)? {
            let seq = session.state.as_ref().map_or(0, |state| state.seq);
            let page: SpaceChangesResponse = self
                .call_json(
                    &session.row.relay_base_url,
                    request(
                        SpaceMethod::Get,
                        format!(
                            "/v1/spaces/{space_id}/changes?events_after={seq}&recipes_after={}&limit={PAGE_SIZE}",
                            session.row.recipes_cursor
                        ),
                    )
                    .with_member(&session.identity)
                    .with_limit(MAX_PAGE_BYTES),
                )
                .await?;
            let more = page.more;
            let new_recipes = page
                .recipes
                .iter()
                .any(|change| change.change > session.row.recipes_cursor);
            let applied = self.apply_page(&session, page)?;
            // Una página que no aporta nada no puede repetir la petición sin fin.
            let advanced = new_recipes || !applied.is_empty();
            hashes.extend(applied);
            if !more || !advanced {
                break;
            }
        }
        Ok(hashes)
    }

    /// Guarda una página: los apuntes en una transacción y las cabeceras, con su cursor, en otra.
    fn apply_page(
        &self,
        session: &Session,
        page: SpaceChangesResponse,
    ) -> Result<Vec<String>, SpaceFailure> {
        let space_id = &session.row.space_id;
        let applied = if page.events.is_empty() {
            None
        } else {
            apply_events(session, &page.events)?
        };
        let mut hashes = Vec::new();
        if let Some(log) = applied {
            let update = SpaceLogUpdate {
                state_json: to_json(&log.state)?,
                keys_json: log.keys.to_json()?.to_string(),
                name: log
                    .state
                    .space_name(&log.keys)
                    .unwrap_or_else(|_| session.row.name.clone()),
                admin: log.state.is_admin(session.identity.member_id()),
                status: log.status,
                notices: log.notices,
            };
            self.core.with_inner(|inner| {
                // Entretanto se puede haber restaurado una copia completa.
                let unchanged = inner
                    .db
                    .get_space(space_id)
                    .map_err(db_failure)?
                    .is_some_and(|row| {
                        row.identity_b64 == session.row.identity_b64
                            && row.state_json == session.row.state_json
                    });
                if !unchanged {
                    return Err(SpaceFailure::Outdated.into());
                }
                let deleted = inner
                    .db
                    .apply_space_log(space_id, &update)
                    .map_err(db_failure)?;
                forget_covers(inner, &deleted);
                Ok(())
            })?;
            hashes = log.hashes;
            if let Some(failure) = log.failure {
                return Err(failure);
            }
            // Las recetas pueden estar firmadas por alguien cuyo apunte llega en otra página.
            if log.status != SpaceStatus::Active || page.more {
                return Ok(hashes);
            }
        }
        self.apply_headers(space_id, &session.row, &page)?;
        Ok(hashes)
    }

    fn apply_headers(
        &self,
        space_id: &str,
        asked_with: &SpaceRow,
        page: &SpaceChangesResponse,
    ) -> Result<(), SpaceFailure> {
        self.core.with_inner(|inner| {
            let Some(row) = inner.db.get_space(space_id).map_err(db_failure)? else {
                return Ok(());
            };
            if row.status != SpaceStatus::Active
                || row.identity_b64 != asked_with.identity_b64
                || row.recipes_cursor != asked_with.recipes_cursor
            {
                return Ok(());
            }
            let session = Session::open(row)?;
            let state = session.active_state()?;
            let mut rows: Vec<SpaceRecipeRow> = Vec::new();
            for change in &page.recipes {
                let Ok(header) = change.recipe.parse_header() else {
                    continue;
                };
                // El servidor da una sola versión de cada receta; una repetición se ignora.
                if rows
                    .iter()
                    .any(|row| row.space_recipe_id == header.recipe_id)
                {
                    continue;
                }
                let stored = inner
                    .db
                    .get_space_recipe(space_id, &header.recipe_id)
                    .map_err(db_failure)?;
                rows.extend(next_recipe_row(&session, state, stored, change)?);
            }
            let cursor = page
                .recipes
                .iter()
                .map(|change| change.change)
                .fold(session.row.recipes_cursor, u64::max);
            let deleted = inner
                .db
                .apply_space_headers(
                    space_id,
                    session.row.recipes_cursor,
                    cursor,
                    !page.more,
                    &rows,
                )
                .map_err(db_failure)?
                .unwrap_or_default();
            forget_covers(inner, &deleted);
            Ok(())
        })?;
        Ok(())
    }

    /// Añade un apunte al registro. `build` lo firma sobre el estado al día, o devuelve `None` si ya no
    /// hace falta. Si alguien se adelanta o se pierde la respuesta, se pone al día y repite.
    pub(super) async fn change<F>(&self, space_id: &str, build: F) -> Result<(), SpaceFailure>
    where
        F: Fn(
                &mut SpaceState,
                &SpaceIdentity,
                &EpochKeys,
                i64,
            ) -> Result<Option<SignedSpaceEvent>, SpaceError>
            + Send
            + Sync,
    {
        let mut unanswered: Vec<String> = Vec::new();
        let mut last = SpaceFailure::Outdated;
        for _ in 0..MAX_ATTEMPTS {
            let pulled = self.pull(space_id).await?;
            if unanswered.iter().any(|hash| pulled.contains(hash)) {
                return Ok(());
            }
            let session = self.session(space_id)?;
            let mut state = session.active_state()?.clone();
            let Some(event) = build(
                &mut state,
                &session.identity,
                &session.keys,
                current_unix_seconds(),
            )?
            else {
                return Ok(());
            };
            let result = self
                .call(
                    &session.row.relay_base_url,
                    request(SpaceMethod::Post, format!("/v1/spaces/{space_id}/events"))
                        .with_member(&session.identity)
                        .with_body(to_json(&event)?.into_bytes()),
                )
                .await;
            match result {
                Ok(_) => {
                    // Las claves de una época nueva van en el propio apunte, también para quien firma.
                    self.apply_page(
                        &session,
                        SpaceChangesResponse {
                            events: vec![event],
                            recipes: Vec::new(),
                            more: true,
                            pending_requests: 0,
                        },
                    )?;
                    return Ok(());
                }
                Err(SpaceFailure::Outdated) => last = SpaceFailure::Outdated,
                Err(err @ SpaceFailure::Offline(TransportError::NoAnswer)) => {
                    unanswered.push(event.hash_b64());
                    last = err;
                }
                Err(err) => return Err(err),
            }
        }
        // El último intento tampoco tuvo respuesta, pero puede haberse aplicado.
        let pulled = self.pull(space_id).await?;
        if unanswered.iter().any(|hash| pulled.contains(hash)) {
            return Ok(());
        }
        Err(last)
    }

    async fn rekey_if_needed(&self, space_id: &str) -> Result<(), SpaceFailure> {
        let session = self.session(space_id)?;
        if !session.active_state()?.needs_rekey || !session.row.admin {
            return Ok(());
        }
        self.change(space_id, |state, identity, keys, at| {
            if !state.needs_rekey || !state.is_admin(identity.member_id()) {
                return Ok(None);
            }
            state
                .rekey(identity, keys, at)
                .map(|(event, _)| Some(event))
        })
        .await
    }

    /// Lee las peticiones sin contestar. Las que no se pueden abrir se ignoran.
    pub(super) async fn refresh_requests(&self, space_id: &str) -> Result<(), SpaceFailure> {
        let Some(session) = self.current_session(space_id)? else {
            return Ok(());
        };
        let state = session.active_state()?;
        if !session.row.admin {
            return Ok(());
        }
        let Some(secret) = state.invite_secret(&session.keys)? else {
            return Ok(());
        };
        let response: JoinRequestsResponse = self
            .call_json(
                &session.row.relay_base_url,
                request(SpaceMethod::Get, format!("/v1/spaces/{space_id}/requests"))
                    .with_member(&session.identity),
            )
            .await?;
        let requests: Vec<StoredRequest> = response
            .requests
            .into_iter()
            .filter_map(|pending| {
                let request = secret.open_request(space_id, &pending.sealed_b64).ok()?;
                let valid = request.keys.member_id().ok()? == pending.member_id
                    && !state.members.contains_key(&pending.member_id);
                valid.then_some(StoredRequest {
                    member_id: pending.member_id,
                    request,
                })
            })
            .collect();
        self.save_requests(space_id, &requests)
    }

    fn save_requests(
        &self,
        space_id: &str,
        requests: &[StoredRequest],
    ) -> Result<(), SpaceFailure> {
        let json = to_json(&requests)?;
        let people: Vec<(String, String)> = requests
            .iter()
            .map(|item| (item.member_id.clone(), item.request.name.clone()))
            .collect();
        Ok(self.core.with_inner(|inner| {
            inner
                .db
                .set_space_requests(space_id, &json, &people, current_unix_seconds())
                .map_err(db_failure)
        })?)
    }

    /// Quita una petición ya contestada.
    pub(super) fn drop_request(&self, space_id: &str, member_id: &str) -> Result<(), SpaceFailure> {
        let mut requests = stored_requests(&self.session(space_id)?.row);
        requests.retain(|item| item.member_id != member_id);
        self.save_requests(space_id, &requests)
    }

    // -----------------------------------------------------------------------
    // Enviar recetas
    // -----------------------------------------------------------------------

    /// Envía los cambios pendientes de un buzón. Sin conexión se detiene; otro fallo pasa al siguiente.
    pub async fn push(&self, space_id: &str) -> Result<(), SpaceFailure> {
        let pending: Vec<String> = self.core.with_inner(|inner| {
            Ok(inner
                .db
                .list_space_recipes(space_id)
                .map_err(db_failure)?
                .into_iter()
                .filter(|row| row.pending.is_some())
                .map(|row| row.space_recipe_id)
                .collect())
        })?;
        let mut first_failure = None;
        for space_recipe_id in pending {
            let _gate = self.core.inner.space_gate.lock().await;
            match self.push_one(space_id, &space_recipe_id).await {
                Ok(()) => {}
                Err(err) if err.is_offline() => return Err(err),
                Err(err) => {
                    first_failure.get_or_insert(err);
                }
            }
        }
        first_failure.map_or(Ok(()), Err)
    }

    /// Envía los cambios pendientes de todos los buzones.
    pub async fn push_all(&self) -> Result<(), TauriBoundaryError> {
        let ids: Vec<String> = self.core.with_inner(|inner| {
            Ok(inner
                .db
                .list_spaces()
                .map_err(db_failure)?
                .into_iter()
                .filter(|row| row.status == SpaceStatus::Active)
                .map(|row| row.space_id)
                .collect())
        })?;
        let mut first_failure = None;
        for id in ids {
            if let Err(err) = self.push(&id).await {
                first_failure.get_or_insert(err);
            }
        }
        Ok(first_failure.map_or(Ok(()), Err)?)
    }

    /// Envía un cambio recién hecho, salvo que haya otra operación en marcha: entonces lo enviará la
    /// siguiente sincronización.
    pub(super) async fn push_now(
        &self,
        space_id: &str,
        space_recipe_id: &str,
    ) -> Result<(), SpaceFailure> {
        match self.core.inner.space_gate.try_lock() {
            Ok(_gate) => self.push_one(space_id, space_recipe_id).await,
            Err(_) => Ok(()),
        }
    }

    async fn push_one(&self, space_id: &str, space_recipe_id: &str) -> Result<(), SpaceFailure> {
        let mut checked = false;
        for _ in 0..MAX_ATTEMPTS {
            let Some(session) = self.current_session(space_id)? else {
                return Ok(());
            };
            let (header_json, body) =
                match self.prepare_change(&session, space_recipe_id, checked)? {
                    NextPush::Nothing => return Ok(()),
                    NextPush::CheckServer => {
                        self.pull(space_id).await?;
                        checked = true;
                        continue;
                    }
                    NextPush::Send { header_json, body } => (header_json, body),
                };
            let sent = self
                .call(
                    &session.row.relay_base_url,
                    request(
                        SpaceMethod::Put,
                        format!("/v1/spaces/{space_id}/recipes/{space_recipe_id}"),
                    )
                    .with_member(&session.identity)
                    .with_body(body),
                )
                .await;
            match sent {
                Ok(_) => {
                    return Ok(self.core.with_inner(|inner| {
                        inner
                            .db
                            .ack_space_recipe(space_id, space_recipe_id, &header_json)
                            .map_err(db_failure)
                    })?)
                }
                Err(SpaceFailure::Outdated) => {
                    self.pull(space_id).await?;
                    checked = true;
                }
                Err(err @ SpaceFailure::Offline(TransportError::NotSent)) => {
                    self.core.with_inner(|inner| {
                        inner
                            .db
                            .forget_space_recipe_sending(space_id, space_recipe_id, &header_json)
                            .map_err(db_failure)
                    })?;
                    return Err(err);
                }
                Err(err) => {
                    if err.is_refused_with("space_not_allowed") {
                        // Ya no es persona encargada: la receta que había quitado se vuelve a descargar.
                        self.drop_change(space_id, space_recipe_id)?;
                    }
                    return Err(err);
                }
            }
        }
        Err(SpaceFailure::Outdated)
    }

    fn drop_change(&self, space_id: &str, space_recipe_id: &str) -> Result<(), SpaceFailure> {
        Ok(self.core.with_inner(|inner| {
            inner
                .db
                .drop_refused_space_change(space_id, space_recipe_id)
                .map_err(db_failure)
        })?)
    }

    /// Cifra y firma el cambio pendiente y guarda su cabecera antes de enviarlo.
    fn prepare_change(
        &self,
        session: &Session,
        space_recipe_id: &str,
        checked: bool,
    ) -> Result<NextPush, SpaceFailure> {
        let space_id = session.row.space_id.as_str();
        let state = session.active_state()?;
        let loaded = self.core.with_inner(|inner| {
            let Some(row) = inner
                .db
                .get_space_recipe(space_id, space_recipe_id)
                .map_err(db_failure)?
            else {
                return Ok(None);
            };
            let Some(pending) = row.pending else {
                return Ok(None);
            };
            let (recipe, cover) = match &row.recipe_id {
                Some(id) => (
                    inner.db.get_recipe(id).map_err(db_failure)?,
                    inner.cover_images.get(id).cloned(),
                ),
                None => (None, None),
            };
            Ok(Some((row, pending, recipe, cover)))
        })?;
        let Some((row, pending, recipe, cover)) = loaded else {
            return Ok(NextPush::Nothing);
        };
        if row.inflight_json.is_some() && !checked {
            return Ok(NextPush::CheckServer);
        }
        let previous = row.header_json.as_deref().map(parse_header).transpose()?;
        let now = current_unix_seconds();
        let (signed, blob) = match (pending, previous, recipe) {
            (SpacePendingOp::Put, previous, Some(recipe)) => {
                // Dentro del buzón la receta lleva otro identificador: con el del móvil se sabría que
                // la misma receta está en otro buzón.
                let bundle = ShareBundleV1::single(
                    recipe.doc.rekeyed_as(space_recipe_id),
                    cover.as_deref().and_then(cover_for_space),
                    Some(session.row.my_name.clone()),
                    now,
                );
                state.seal_recipe(
                    &session.identity,
                    &session.keys,
                    space_recipe_id,
                    previous.as_ref(),
                    &bundle,
                    now,
                )?
            }
            (SpacePendingOp::Retire, Some(previous), _) => {
                match state.retire_recipe(&session.identity, &previous, now) {
                    Ok(signed) => (signed, Vec::new()),
                    Err(err) => {
                        if err == SpaceError::NotAllowed {
                            self.drop_change(space_id, space_recipe_id)?;
                        }
                        return Err(err.into());
                    }
                }
            }
            // No llegó a entrar en el buzón: no hay nada que retirar.
            (SpacePendingOp::Retire, None, _) => {
                self.drop_change(space_id, space_recipe_id)?;
                return Ok(NextPush::Nothing);
            }
            (SpacePendingOp::Put, _, None) => return Ok(NextPush::Nothing),
        };
        let header_json = to_json(&signed)?;
        self.core.with_inner(|inner| {
            inner
                .db
                .note_space_recipe_sending(space_id, space_recipe_id, &header_json, row.revision)
                .map_err(db_failure)
        })?;
        Ok(NextPush::Send {
            body: encode_space_recipe_body(&signed, &blob)?,
            header_json,
        })
    }

    // -----------------------------------------------------------------------
    // Descargar recetas
    // -----------------------------------------------------------------------

    /// Descarga las recetas cuya última versión no está en el móvil. No retiene `space_gate`: al
    /// guardar se comprueba que la versión sigue siendo la misma.
    async fn download_missing(&self, space_id: &str) -> Result<(), SpaceFailure> {
        let Some(session) = self
            .current_session(space_id)?
            .filter(|session| session.active_state().is_ok())
        else {
            return Ok(());
        };
        let rows: Vec<SpaceRecipeRow> = self.core.with_inner(|inner| {
            Ok(inner
                .db
                .list_space_recipes(space_id)
                .map_err(db_failure)?
                .into_iter()
                .filter(|row| row.content == SpaceContent::Missing && row.pending.is_none())
                .collect())
        })?;
        for row in rows {
            let Some(header_json) = row.header_json.as_deref() else {
                continue;
            };
            let header = parse_header(header_json)?;
            if !session.keys.contains(header.epoch) {
                // La clave llega con un apunte posterior; se reintenta en la próxima sincronización.
                continue;
            }
            let blob = self
                .call(
                    &session.row.relay_base_url,
                    request(
                        SpaceMethod::Get,
                        format!(
                            "/v1/spaces/{space_id}/recipes/{}/blob?version={}",
                            row.space_recipe_id, header.version
                        ),
                    )
                    .with_member(&session.identity)
                    .with_limit(MAX_SHARE_BLOB_BYTES),
                )
                .await;
            let blob = match blob {
                Ok(blob) => blob,
                // Ya hay otra versión: llegará con los próximos cambios.
                Err(err) if err.is_refused_with("space_blob_not_found") => continue,
                Err(err) => return Err(err),
            };
            if header.check_blob(&blob).is_err() {
                continue;
            }
            let readable = match header.open_blob(&session.keys, &blob) {
                Ok(bundle) => self
                    .core
                    .with_inner(|inner| save_downloaded(inner, &row, header_json, bundle))?,
                Err(_) => false,
            };
            if !readable {
                self.core.with_inner(|inner| {
                    inner
                        .db
                        .mark_space_recipe_unreadable(space_id, &row.space_recipe_id, header_json)
                        .map_err(db_failure)
                })?;
            }
        }
        Ok(())
    }
}

/// Guarda una receta descargada, con su foto, en las tablas de recetas normales. Devuelve `false` si el
/// contenido no es una receta que se pueda guardar.
fn save_downloaded(
    inner: &mut CoreInner,
    row: &SpaceRecipeRow,
    header_json: &str,
    bundle: ShareBundleV1,
) -> Result<bool, TauriBoundaryError> {
    let Some(entry) = bundle.recipes.into_iter().next() else {
        return Ok(false);
    };
    if row.mine && row.recipe_id.is_none() {
        // Al restaurar una copia anterior, la receta puede estar en el móvil sin que conste que se puso
        // en el buzón.
        let marked = inner.db.recipe_spaces(None).map_err(db_failure)?;
        let twin = inner
            .db
            .list_active_recipes()
            .map_err(db_failure)?
            .into_iter()
            .find(|stored| {
                stored.doc.has_same_content_ignoring_ids(&entry.doc)
                    && marked.get(&stored.doc.id).is_none_or(|spaces| {
                        !spaces.read_only && spaces.marks.iter().all(|m| m.space_id != row.space_id)
                    })
            });
        if let Some(twin) = twin {
            inner
                .db
                .link_own_space_recipe(
                    &row.space_id,
                    &row.space_recipe_id,
                    header_json,
                    &twin.doc.id,
                )
                .map_err(db_failure)?;
            return Ok(true);
        }
    }

    // El identificador local lo elige este móvil: el que trae el documento podría ser el de otra receta.
    let recipe_id = row.recipe_id.clone().unwrap_or_else(new_uuid_v7);
    let source_type = if row.mine {
        SourceType::Manual
    } else {
        SourceType::Shared
    };
    let Ok(mut input) = prepare_save_input(
        &inner.catalog_index,
        entry.doc.rekeyed_as(&recipe_id),
        source_type,
        ExtractionEngine::RustHeuristic,
    ) else {
        return Ok(false);
    };
    input.shared_by = (!row.mine && !row.author_name.is_empty()).then(|| row.author_name.clone());

    // La foto se escribe antes: si la app se cierra a medias, la receta se vuelve a descargar entera.
    let cover = entry
        .cover_webp
        .as_deref()
        .and_then(cover_data_url_from_bytes);
    if let Some(cover) = &cover {
        store_cover(inner.media_dir.as_deref(), &recipe_id, cover);
    }
    let saved = inner
        .db
        .save_space_recipe_content(&row.space_id, &row.space_recipe_id, header_json, &input)
        .map_err(db_failure)?;
    let Some((stored, _)) = saved else {
        // Ha llegado otra versión mientras se descargaba esta.
        if row.recipe_id.is_none() {
            forget_covers(inner, std::slice::from_ref(&recipe_id));
        }
        return Ok(true);
    };
    match cover {
        Some(cover) => {
            inner.cover_images.insert(recipe_id.clone(), cover);
        }
        None => forget_covers(inner, std::slice::from_ref(&recipe_id)),
    }
    index_recipe_embedding(&mut inner.db, &inner.embedder, &stored)?;
    if row.mine && !row.detached {
        enqueue_sync_for_active_browsers(
            &mut inner.db,
            &inner.linked_browsers,
            &recipe_id,
            PendingSyncOp::Upsert,
            None,
        )?;
    }
    Ok(true)
}
