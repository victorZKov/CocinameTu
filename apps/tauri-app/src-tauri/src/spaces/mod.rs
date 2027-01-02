//! Buzones compartidos en la app (`BUZONES_SPEC.md`): acciones de la persona y vistas para la interfaz.
//! La sincronización está en `engine.rs`.
//!
//! Las funciones que usan la red preparan los datos con el estado bloqueado, lo sueltan, hacen la
//! petición y vuelven a bloquearlo para guardar. `space_gate` evita que dos operaciones de buzones
//! cambien el registro a la vez; no impide usar el resto de la app.

mod cover;
mod engine;
mod failure;
#[cfg(test)]
mod tests;
pub mod transport;

use std::collections::HashMap;
use std::fs;
use std::time::Duration;

use recetario_crypto::space_wire::{CreateSpaceRequest, SpaceInviteResponse};
use recetario_crypto::spaces::{
    generate_space_recipe_id, parse_space_invite, EpochKeys, InviteInfo, InviteSecret, JoinRequest,
    SpaceError, SpaceIdentity, SpaceState,
};
use recetario_db::{
    Database, PendingSyncOp, RecipeSpaces, SaveRecipeInput, SpaceNotice, SpaceRow, SpaceStatus,
    StoredRecipe,
};
use recetario_domain::relay_protocol::current_unix_seconds;
use recetario_domain::SourceType;
use serde::{Deserialize, Serialize};

use self::engine::Session;
pub(crate) use self::failure::db_failure;
pub use self::failure::SpaceFailure;
use self::failure::{invalid_invite, not_a_member};
use self::transport::{HttpSpaceTransport, SpaceMethod, SpaceTransport, TransportError};
use crate::sharing::{
    invalid_server_error, is_allowed_server_origin, sharing_error, DEFAULT_RELAY_BASE_URL,
};
use crate::{
    cover_path, enqueue_sync_for_active_browsers, index_recipe_embedding, map_stored_to_card,
    store_cover, CoreInner, RecipeCardDto, TauriBoundaryError, TauriCoreState,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceMemberDto {
    pub member_id: String,
    pub name: String,
    pub admin: bool,
    pub founder: bool,
    pub me: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRequestDto {
    pub member_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceDto {
    pub space_id: String,
    pub name: String,
    pub color: u8,
    pub status: SpaceStatus,
    pub my_name: String,
    pub admin: bool,
    pub can_close: bool,
    /// Es la única persona encargada y hay más gente: tiene que nombrar a otra antes de salir.
    pub last_admin: bool,
    pub members: Vec<SpaceMemberDto>,
    pub requests: Vec<SpaceRequestDto>,
    pub recipe_count: u32,
    pub muted: bool,
    pub unsent_changes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceInvitePreviewDto {
    pub space_id: String,
    pub space_name: String,
    pub invited_by: String,
    pub status: Option<SpaceStatus>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceSyncDto {
    pub offline: bool,
}

/// Petición de entrada guardada hasta que se contesta.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRequest {
    member_id: String,
    request: JoinRequest,
}

fn stored_requests(row: &SpaceRow) -> Vec<StoredRequest> {
    serde_json::from_str(&row.requests_json).unwrap_or_default()
}

/// Invitación leída de un texto pegado.
struct Invite {
    base_url: String,
    space_id: String,
    secret: InviteSecret,
}

fn read_invite(text: &str) -> Result<Invite, TauriBoundaryError> {
    let (space_id, secret) = parse_space_invite(text).ok_or_else(|| {
        sharing_error(
            "space_invite_unreadable",
            "Esto no parece una invitación. Copia el enlace entero, hasta el final.",
        )
    })?;
    let marker = format!("/b/{space_id}#");
    let base_url = text
        .split_whitespace()
        .find_map(|word| {
            let before = word.split_once(&marker)?.0;
            // `cocinametu://b/…`, el botón «Abrir CocinameTu» de la web: no dice el servidor.
            if before.ends_with("cocinametu:/") {
                return Some(DEFAULT_RELAY_BASE_URL.to_string());
            }
            before.find("http").map(|start| before[start..].to_string())
        })
        .filter(|origin| is_allowed_server_origin(origin))
        .ok_or_else(invalid_server_error)?;
    Ok(Invite {
        base_url,
        space_id,
        secret,
    })
}

fn clean_words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Añade a la tarjeta los buzones en los que está la receta.
pub(crate) fn mark_card(card: &mut RecipeCardDto, spaces: RecipeSpaces) {
    card.spaces = spaces.marks;
    card.read_only = spaces.read_only;
}

/// Tarjeta de una receta guardada, con sus marcas.
pub(crate) fn card_with_spaces(
    db: &Database,
    stored: StoredRecipe,
    cover_images: &HashMap<String, String>,
) -> Result<RecipeCardDto, TauriBoundaryError> {
    let spaces = db
        .recipe_spaces(Some(&stored.doc.id))
        .map_err(db_failure)?
        .remove(&stored.doc.id)
        .unwrap_or_default();
    let mut card = map_stored_to_card(stored, cover_images);
    mark_card(&mut card, spaces);
    Ok(card)
}

/// Borra las fotos de las recetas que ya no están en el móvil.
fn forget_covers(inner: &mut CoreInner, recipe_ids: &[String]) {
    for id in recipe_ids {
        inner.cover_images.remove(id);
        if let Some(path) = cover_path(inner.media_dir.as_deref(), id) {
            let _ = fs::remove_file(path);
        }
    }
}

fn space_dto(db: &Database, row: &SpaceRow) -> Result<SpaceDto, TauriBoundaryError> {
    let counts = db.space_counts(&row.space_id).map_err(db_failure)?;
    let mut dto = SpaceDto {
        space_id: row.space_id.clone(),
        name: row.name.clone(),
        color: row.color,
        status: row.status,
        my_name: row.my_name.clone(),
        admin: row.admin,
        can_close: false,
        last_admin: false,
        members: Vec::new(),
        requests: stored_requests(row)
            .into_iter()
            .map(|item| SpaceRequestDto {
                member_id: item.member_id,
                name: item.request.name,
            })
            .collect(),
        recipe_count: counts.recipes,
        muted: row.muted,
        unsent_changes: counts.unsent,
    };
    if row.status != SpaceStatus::Active {
        return Ok(dto);
    }
    let session = Session::open(row.clone())?;
    let state = session.active_state()?;
    let me = session.identity.member_id();
    dto.can_close = state.can_close(me);
    dto.members = state
        .members
        .iter()
        .filter(|(_, member)| member.active)
        .map(|(id, member)| SpaceMemberDto {
            member_id: id.clone(),
            name: state.member_name(id, &session.keys).unwrap_or_default(),
            admin: member.admin,
            founder: *id == state.founder_id,
            me: id == me,
        })
        .collect();
    // Quien lo creó, las demás personas encargadas y el resto por nombre.
    dto.members
        .sort_by_key(|m| (!m.founder, !m.admin, m.name.to_lowercase()));
    dto.last_admin =
        row.admin && dto.members.len() > 1 && dto.members.iter().all(|m| m.me || !m.admin);
    Ok(dto)
}

impl TauriCoreState {
    /// Acciones de los buzones con la conexión real.
    pub fn spaces(&self) -> Result<Spaces<HttpSpaceTransport>, TauriBoundaryError> {
        Ok(Spaces::new(self.clone(), HttpSpaceTransport::new()?))
    }

    pub fn spaces_with_timeout(
        &self,
        timeout: Duration,
    ) -> Result<Spaces<HttpSpaceTransport>, TauriBoundaryError> {
        Ok(Spaces::new(
            self.clone(),
            HttpSpaceTransport::with_timeout(timeout)?,
        ))
    }

    fn with_inner<R>(
        &self,
        work: impl FnOnce(&mut CoreInner) -> Result<R, TauriBoundaryError>,
    ) -> Result<R, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        work(&mut guard)
    }

    /// Buzones guardados. No usa la red.
    pub fn list_spaces(&self) -> Result<Vec<SpaceDto>, TauriBoundaryError> {
        self.with_inner(|inner| {
            inner
                .db
                .list_spaces()
                .map_err(db_failure)?
                .iter()
                // Hasta que el servidor lo confirme no se sabe si el buzón existe.
                .filter(|row| row.unsent_genesis_json.is_none())
                .map(|row| space_dto(&inner.db, row))
                .collect()
        })
    }

    fn space_view(&self, space_id: &str) -> Result<SpaceDto, TauriBoundaryError> {
        self.with_inner(|inner| {
            let row = inner.db.get_space(space_id).map_err(db_failure)?;
            space_dto(&inner.db, &row.ok_or_else(not_a_member)?)
        })
    }

    pub fn mute_space(&self, space_id: &str, muted: bool) -> Result<(), TauriBoundaryError> {
        self.with_inner(|inner| {
            inner
                .db
                .set_space_muted(space_id, muted)
                .map(|_| ())
                .map_err(db_failure)
        })
    }

    /// Quita de la lista un buzón en el que ya no se está.
    pub fn forget_space(&self, space_id: &str) -> Result<(), TauriBoundaryError> {
        self.with_inner(|inner| {
            let Some(row) = inner.db.get_space(space_id).map_err(db_failure)? else {
                return Ok(());
            };
            if matches!(row.status, SpaceStatus::Active | SpaceStatus::Waiting) {
                return Err(sharing_error(
                    "space_still_member",
                    "Todavía estás en este buzón. Sal de él antes de quitarlo de la lista.",
                ));
            }
            let deleted = inner.db.delete_space(space_id).map_err(db_failure)?;
            forget_covers(inner, &deleted);
            Ok(())
        })
    }

    pub fn list_space_notices(&self) -> Result<Vec<SpaceNotice>, TauriBoundaryError> {
        self.with_inner(|inner| {
            inner
                .db
                .list_space_notices(current_unix_seconds())
                .map_err(db_failure)
        })
    }

    pub fn mark_space_notices_seen(&self) -> Result<(), TauriBoundaryError> {
        self.with_inner(|inner| inner.db.mark_space_notices_seen().map_err(db_failure))
    }

    /// Crea una receta propia e independiente a partir de una de un buzón, con su foto.
    pub fn save_space_recipe_copy(&self, recipe_id: &str) -> Result<String, TauriBoundaryError> {
        self.with_inner(|inner| {
            let source = inner
                .db
                .get_recipe(recipe_id)
                .map_err(db_failure)?
                .ok_or_else(|| {
                    sharing_error("recipe_not_found", "Esta receta ya no está en el buzón.")
                })?;
            let mut input = SaveRecipeInput::from_doc(source.doc.rekeyed_copy());
            input.source_type = SourceType::Shared;
            input.extraction_engine = source.extraction_engine;
            input.dietary_flags = source.dietary_flags;
            input.nutrition_per_serving_json = source.nutrition_per_serving_json;
            input.shared_by = source.shared_by;
            let stored = inner.db.save_recipe(&input).map_err(db_failure)?;
            let copy_id = stored.doc.id.clone();
            index_recipe_embedding(&mut inner.db, &inner.embedder, &stored)?;
            if let Some(cover) = inner.cover_images.get(recipe_id).cloned() {
                store_cover(inner.media_dir.as_deref(), &copy_id, &cover);
                inner.cover_images.insert(copy_id.clone(), cover);
            }
            enqueue_sync_for_active_browsers(
                &mut inner.db,
                &inner.linked_browsers,
                &copy_id,
                PendingSyncOp::Upsert,
                None,
            )?;
            Ok(copy_id)
        })
    }

    /// Hay recetas puestas, corregidas o quitadas que falta enviar.
    pub fn has_unsent_space_changes(&self) -> bool {
        self.list_spaces()
            .is_ok_and(|spaces| spaces.iter().any(|space| space.unsent_changes > 0))
    }
}

/// Acciones de los buzones que usan la red.
pub struct Spaces<T> {
    core: TauriCoreState,
    transport: T,
}

impl<T: SpaceTransport> Spaces<T> {
    pub fn new(core: TauriCoreState, transport: T) -> Self {
        Self { core, transport }
    }

    /// Crea un buzón. Guarda las claves antes de enviar nada: si se pierde la respuesta, repetirlo con
    /// los mismos nombres o sincronizar termina el mismo buzón.
    pub async fn create(&self, name: &str, my_name: &str) -> Result<SpaceDto, TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        let (clean_name, clean_mine) = (clean_words(name), clean_words(my_name));
        let base_url = self.core.relay_base_url()?;
        let unfinished = self.core.with_inner(|inner| {
            Ok(inner
                .db
                .list_spaces()
                .map_err(db_failure)?
                .into_iter()
                .find(|row| {
                    row.unsent_genesis_json.is_some()
                        && row.name == clean_name
                        && row.my_name == clean_mine
                        && row.relay_base_url == base_url
                }))
        })?;
        let mut may_exist = unfinished.is_some();
        let row = match unfinished {
            Some(row) => row,
            None => self.save_new_space(new_space(base_url, clean_name, clean_mine)?)?,
        };
        let mut result = self.finish_creation(&row).await;
        if is_unanswered(&result) {
            may_exist = true;
            result = self.finish_creation(&row).await;
        }
        let Err(err) = result else {
            return self.core.space_view(&row.space_id);
        };
        if may_exist
            && !err.is_refused_with("space_create_rate_limited")
            && (err.is_offline() || err.is_server_trouble())
        {
            return Err(sharing_error(
                "space_unconfirmed",
                "No sabemos si el buzón se ha creado, porque se ha cortado la conexión. Prueba otra vez con los mismos nombres: no se creará dos veces.",
            ));
        }
        self.core.with_inner(|inner| {
            inner
                .db
                .delete_space(&row.space_id)
                .map(|_| ())
                .map_err(db_failure)
        })?;
        Err(err.into())
    }

    /// Guarda un buzón nuevo con el color menos repetido.
    fn save_new_space(&self, mut row: SpaceRow) -> Result<SpaceRow, TauriBoundaryError> {
        self.core.with_inner(|inner| {
            row.color = inner.db.next_space_color().map_err(db_failure)?;
            inner.db.save_space(&row).map_err(db_failure)?;
            Ok(row)
        })
    }

    async fn invite_info(&self, invite: &Invite) -> Result<InviteInfo, SpaceFailure> {
        let response: SpaceInviteResponse = self
            .call_json(
                &invite.base_url,
                engine::request(
                    SpaceMethod::Get,
                    format!("/v1/spaces/{}/invite", invite.space_id),
                )
                .with_invite(&invite.secret),
            )
            .await?;
        Ok(invite
            .secret
            .open_info(&invite.space_id, &response.info_b64)?)
    }

    pub async fn preview_invite(
        &self,
        text: &str,
    ) -> Result<SpaceInvitePreviewDto, TauriBoundaryError> {
        let invite = read_invite(text)?;
        let info = self.invite_info(&invite).await?;
        let status = self.core.with_inner(|inner| {
            Ok(inner
                .db
                .get_space(&invite.space_id)
                .map_err(db_failure)?
                .map(|row| row.status))
        })?;
        Ok(SpaceInvitePreviewDto {
            space_id: invite.space_id,
            space_name: clean_words(&info.space_name),
            invited_by: clean_words(&info.invited_by),
            status,
        })
    }

    /// Pide entrar en un buzón. Si ya se está esperando, cambia el nombre y usa el enlace nuevo.
    pub async fn request_join(
        &self,
        text: &str,
        my_name: &str,
    ) -> Result<SpaceDto, TauriBoundaryError> {
        let invite = read_invite(text)?;
        let _gate = self.core.inner.space_gate.lock().await;
        let info = self.invite_info(&invite).await?;
        let previous = self
            .core
            .with_inner(|inner| inner.db.get_space(&invite.space_id).map_err(db_failure))?;
        if previous
            .as_ref()
            .is_some_and(|row| row.status == SpaceStatus::Active)
        {
            return self.core.space_view(&invite.space_id);
        }
        let waiting = previous
            .as_ref()
            .filter(|row| row.status == SpaceStatus::Waiting);
        // Quien salió, o no fue aceptado, vuelve a pedirlo con una identidad nueva.
        let identity = match waiting {
            Some(row) => SpaceIdentity::from_secret_b64(&row.identity_b64),
            None => SpaceIdentity::generate(),
        }
        .map_err(SpaceFailure::from)?;
        // Comprueba el nombre antes de guardar nada.
        invite
            .secret
            .seal_request(&invite.space_id, &identity, my_name)
            .map_err(SpaceFailure::from)?;
        let fresh = SpaceRow {
            space_id: invite.space_id.clone(),
            relay_base_url: invite.base_url,
            identity_b64: identity.to_secret_b64().to_string(),
            keys_json: "{}".to_string(),
            state_json: None,
            name: clean_words(&info.space_name),
            my_name: clean_words(my_name),
            color: previous.as_ref().map_or(0, |row| row.color),
            status: SpaceStatus::Waiting,
            admin: false,
            muted: previous.as_ref().is_some_and(|row| row.muted),
            caught_up: false,
            recipes_cursor: 0,
            invite_secret_b64: Some(invite.secret.to_base64url().to_string()),
            genesis_hash_b64: Some(info.genesis_hash_b64),
            unsent_genesis_json: None,
            requests_json: "[]".to_string(),
            created_at: previous
                .as_ref()
                .map_or_else(current_unix_seconds, |row| row.created_at),
        };
        let row = match &previous {
            Some(_) => self.core.with_inner(|inner| {
                inner.db.save_space(&fresh).map_err(db_failure)?;
                Ok(fresh)
            })?,
            None => self.save_new_space(fresh)?,
        };
        let session = Session::open(row)?;
        match self.send_join_request(&session).await {
            Ok(()) => {}
            // Sin respuesta, la petición se repite al sincronizar. Si ya es miembro, también se verá
            // entonces.
            Err(SpaceFailure::Offline(TransportError::NoAnswer)) => {}
            Err(err) if waiting.is_some() && err.is_refused_with("space_request_conflict") => {}
            Err(err) => {
                self.core.with_inner(|inner| match &previous {
                    Some(_) if err.is_refused_with("space_request_rejected") => inner
                        .db
                        .reject_space(&invite.space_id, current_unix_seconds())
                        .map_err(db_failure),
                    Some(old) => inner.db.save_space(old).map_err(db_failure),
                    None => inner
                        .db
                        .delete_space(&invite.space_id)
                        .map(|_| ())
                        .map_err(db_failure),
                })?;
                return Err(err.into());
            }
        }
        self.core.space_view(&invite.space_id)
    }

    /// Retira la petición de entrada. Si entretanto la habían aceptado, sale del buzón.
    pub async fn cancel_join(&self, space_id: &str) -> Result<(), TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        let Some(session) = self.find_session(space_id)? else {
            return Ok(());
        };
        let admitted = session.row.status == SpaceStatus::Active
            || session.state.is_some()
            || self.withdraw_request(&session).await?;
        if admitted {
            let left = self
                .change(space_id, |state, identity, _, at| {
                    state.leave(identity, at).map(Some)
                })
                .await;
            match left {
                // Ya no estaba dentro.
                Ok(()) | Err(SpaceFailure::Space(SpaceError::NotAMember)) => {}
                Err(err) => return Err(err.into()),
            }
        }
        self.core.with_inner(|inner| {
            let deleted = inner.db.delete_space(space_id).map_err(db_failure)?;
            forget_covers(inner, &deleted);
            Ok(())
        })
    }

    pub async fn rename(&self, space_id: &str, name: &str) -> Result<(), TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        let wanted = clean_words(name);
        self.change(space_id, |state, identity, keys, at| {
            if state
                .space_name(keys)
                .is_ok_and(|current| current == wanted)
            {
                return Ok(None);
            }
            state.rename(identity, keys, &wanted, at).map(Some)
        })
        .await?;
        Ok(())
    }

    /// Cierra el buzón para todos.
    pub async fn close(&self, space_id: &str) -> Result<(), TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        let result = self
            .change(space_id, |state, identity, _, at| {
                state.close(identity, at).map(Some)
            })
            .await;
        self.finish_exit(space_id, result, SpaceStatus::Closed)
    }

    /// Sale del buzón. Antes intenta enviar las recetas que estaban pendientes.
    pub async fn leave(&self, space_id: &str) -> Result<(), TauriBoundaryError> {
        let _ = self.push(space_id).await;
        let _gate = self.core.inner.space_gate.lock().await;
        let result = self
            .change(space_id, |state, identity, _, at| {
                state.leave(identity, at).map(Some)
            })
            .await;
        self.finish_exit(space_id, result, SpaceStatus::Left)
    }

    /// Si el servidor ya no conoce el buzón, no hay a quién avisar y basta con dejarlo en el móvil.
    fn finish_exit(
        &self,
        space_id: &str,
        result: Result<(), SpaceFailure>,
        status: SpaceStatus,
    ) -> Result<(), TauriBoundaryError> {
        match result {
            Err(err) if err.is_unknown_member() => self.core.with_inner(|inner| {
                let deleted = inner.db.end_space(space_id, status).map_err(db_failure)?;
                forget_covers(inner, &deleted);
                Ok(())
            }),
            other => Ok(other?),
        }
    }

    /// Enlace de invitación vigente. La primera vez lo crea, y para eso necesita conexión.
    pub async fn invite_link(&self, space_id: &str) -> Result<String, TauriBoundaryError> {
        if let Some(link) = self.current_link(space_id)? {
            return Ok(link);
        }
        self.new_link(space_id, true).await
    }

    /// Crea un enlace nuevo. El anterior deja de servir.
    pub async fn renew_invite(&self, space_id: &str) -> Result<String, TauriBoundaryError> {
        self.new_link(space_id, false).await
    }

    async fn new_link(
        &self,
        space_id: &str,
        only_if_missing: bool,
    ) -> Result<String, TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        self.change(space_id, |state, identity, keys, at| {
            if only_if_missing && state.invite.is_some() {
                return Ok(None);
            }
            state
                .renew_invite(identity, keys, at)
                .map(|(event, _)| Some(event))
        })
        .await?;
        self.current_link(space_id)?.ok_or_else(invalid_invite)
    }

    fn current_link(&self, space_id: &str) -> Result<Option<String>, SpaceFailure> {
        let session = self.session(space_id)?;
        let state = session.active_state()?;
        if !state.is_admin(session.identity.member_id()) {
            return Err(SpaceError::NotAllowed.into());
        }
        Ok(state.invite_secret(&session.keys)?.map(|secret| {
            secret
                .link(&session.row.relay_base_url, space_id)
                .to_string()
        }))
    }

    pub async fn admit(&self, space_id: &str, member_id: &str) -> Result<(), TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        let find = || -> Result<Option<JoinRequest>, SpaceFailure> {
            Ok(stored_requests(&self.session(space_id)?.row)
                .into_iter()
                .find(|item| item.member_id == member_id)
                .map(|item| item.request))
        };
        let request = match find()? {
            Some(request) => request,
            None => {
                self.refresh_requests(space_id).await?;
                find()?.ok_or_else(|| {
                    sharing_error(
                        "space_request_gone",
                        "Esta persona ya no está esperando para entrar.",
                    )
                })?
            }
        };
        self.change(space_id, |state, identity, keys, at| {
            if state.members.contains_key(member_id) {
                return Ok(None);
            }
            state.admit(identity, keys, &request, at).map(Some)
        })
        .await?;
        Ok(self.drop_request(space_id, member_id)?)
    }

    pub async fn reject(&self, space_id: &str, member_id: &str) -> Result<(), TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        let session = self.session(space_id)?;
        session.active_state()?;
        // La ruta se construye con un identificador que ha llegado de una petición comprobada.
        if !recetario_crypto::spaces::is_space_id(member_id) {
            return Ok(());
        }
        let sent = self
            .call(
                &session.row.relay_base_url,
                engine::request(
                    SpaceMethod::Delete,
                    format!("/v1/spaces/{space_id}/requests/{member_id}"),
                )
                .with_member(&session.identity),
            )
            .await;
        match sent {
            Ok(_) => {}
            Err(err) if err.is_refused_with("space_request_not_found") => {}
            Err(err) => return Err(err.into()),
        }
        Ok(self.drop_request(space_id, member_id)?)
    }

    pub async fn set_admin(
        &self,
        space_id: &str,
        member_id: &str,
        admin: bool,
    ) -> Result<(), TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        self.change(space_id, |state, identity, _, at| {
            if state
                .active_member(member_id)
                .is_some_and(|member| member.admin == admin)
            {
                return Ok(None);
            }
            state.set_admin(identity, member_id, admin, at).map(Some)
        })
        .await?;
        Ok(())
    }

    /// Saca a una persona y abre una época nueva para el resto.
    pub async fn remove(&self, space_id: &str, member_id: &str) -> Result<(), TauriBoundaryError> {
        let _gate = self.core.inner.space_gate.lock().await;
        self.change(space_id, |state, identity, keys, at| {
            if state.active_member(member_id).is_none() {
                return Ok(None);
            }
            state
                .remove(identity, keys, member_id, at)
                .map(|(event, _)| Some(event))
        })
        .await?;
        Ok(())
    }

    /// Pone una receta propia en un buzón. Sin conexión queda pendiente; si no cabe, no se pone.
    pub async fn put_recipe(
        &self,
        recipe_id: &str,
        space_id: &str,
    ) -> Result<(), TauriBoundaryError> {
        self.session(space_id)?.active_state()?;
        let space_recipe_id = generate_space_recipe_id().map_err(SpaceFailure::from)?;
        self.core.with_inner(|inner| {
            inner
                .db
                .put_recipe_in_space(space_id, recipe_id, &space_recipe_id)
                .map_err(db_failure)
        })?;
        match self.push_now(space_id, &space_recipe_id).await {
            Err(err) if err.is_limit() => {
                self.core.with_inner(|inner| {
                    inner
                        .db
                        .drop_refused_space_change(space_id, &space_recipe_id)
                        .map_err(db_failure)
                })?;
                Err(err.into())
            }
            _ => Ok(()),
        }
    }

    /// Quita una receta del buzón: la propia, o cualquiera si se es persona encargada.
    pub async fn retire_recipe(
        &self,
        recipe_id: &str,
        space_id: &str,
    ) -> Result<(), TauriBoundaryError> {
        let space_recipe_id = self.core.with_inner(|inner| {
            let mark = inner
                .db
                .recipe_spaces(Some(recipe_id))
                .map_err(db_failure)?
                .remove(recipe_id)
                .and_then(|spaces| spaces.marks.into_iter().find(|m| m.space_id == space_id));
            let Some(mark) = mark else {
                return Ok(None);
            };
            if !mark.can_retire {
                return Err(SpaceFailure::from(SpaceError::NotAllowed).into());
            }
            let row = inner
                .db
                .list_space_recipes(space_id)
                .map_err(db_failure)?
                .into_iter()
                .find(|row| row.recipe_id.as_deref() == Some(recipe_id));
            let deleted = inner
                .db
                .retire_recipe_from_space(space_id, recipe_id)
                .map_err(db_failure)?;
            forget_covers(inner, deleted.as_slice());
            Ok(row.map(|row| row.space_recipe_id))
        })?;
        if let Some(space_recipe_id) = space_recipe_id {
            // Si no se puede enviar ahora, queda pendiente.
            let _ = self.push_now(space_id, &space_recipe_id).await;
        }
        Ok(())
    }
}

fn is_unanswered(result: &Result<(), SpaceFailure>) -> bool {
    matches!(result, Err(SpaceFailure::Offline(TransportError::NoAnswer)))
}

/// Buzón recién firmado, sin enviar.
fn new_space(
    relay_base_url: String,
    name: String,
    my_name: String,
) -> Result<SpaceRow, SpaceFailure> {
    let identity = SpaceIdentity::generate()?;
    let now = current_unix_seconds();
    let founded = SpaceState::found(&identity, &name, &my_name, now)?;
    Ok(SpaceRow {
        space_id: founded.state.space_id.clone(),
        relay_base_url,
        identity_b64: identity.to_secret_b64().to_string(),
        keys_json: founded.keys.to_json()?.to_string(),
        state_json: Some(engine::to_json(&founded.state)?),
        name,
        my_name,
        color: 0,
        status: SpaceStatus::Active,
        admin: true,
        muted: false,
        caught_up: true,
        recipes_cursor: 0,
        invite_secret_b64: None,
        genesis_hash_b64: None,
        unsent_genesis_json: Some(engine::to_json(&CreateSpaceRequest {
            genesis: founded.event,
        })?),
        requests_json: "[]".to_string(),
        created_at: now,
    })
}

fn read_keys(json: &str) -> Result<EpochKeys, SpaceFailure> {
    Ok(EpochKeys::from_json(json.as_bytes())?)
}
