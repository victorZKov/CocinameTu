//! Varios móviles contra un servidor en memoria que aplica el registro con `SpaceState`, como el real.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use recetario_crypto::space_wire::{
    decode_space_recipe_body, CreateSpaceRequest, JoinRequestsResponse, JoinStatus,
    JoinStatusResponse, PendingJoinRequest, PutJoinRequest, SpaceChangesResponse,
    SpaceInviteResponse, SpaceRecipeChange, SPACE_INVITE_HEADER, SPACE_MEMBER_HEADER,
    SPACE_TOKEN_HEADER,
};
use recetario_crypto::spaces::{SignedSpaceEvent, SignedSpaceRecipe, SpaceState};
use recetario_crypto::{blake3_256, decode_base64url, encode_base64url};
use recetario_db::{SpaceNoticeKind, SpaceStatus};
use recetario_domain::SourceType;
use serde::Serialize;

use super::transport::{SpaceMethod, SpaceRequest, SpaceResponse, SpaceTransport, TransportError};
use super::{SpaceDto, Spaces};
use crate::{RecipeCardDto, TauriBoundaryError, TauriCoreState};

// ---------------------------------------------------------------------------
// Servidor en memoria
// ---------------------------------------------------------------------------

struct FakeSpace {
    events: Vec<SignedSpaceEvent>,
    state: SpaceState,
    recipes: BTreeMap<String, (u64, SignedSpaceRecipe, Vec<u8>)>,
    last_change: u64,
    /// Petición cifrada y huella del token de quien la hizo.
    requests: BTreeMap<String, (String, String)>,
    rejected: BTreeSet<String>,
}

#[derive(Default)]
struct FakeServer {
    spaces: Mutex<HashMap<String, FakeSpace>>,
    /// Respuestas que se pierden después de aplicar la petición: método y parte de la ruta.
    lost: Mutex<Vec<(SpaceMethod, &'static str)>>,
    /// Peticiones que se contestan con un error sin aplicarlas.
    refused: Mutex<Vec<(SpaceMethod, &'static str, u16, &'static str)>>,
    /// Ruta y cuerpo de todo lo recibido.
    received: Mutex<Vec<(String, Vec<u8>)>>,
}

type Answer = Result<Vec<u8>, (u16, &'static str)>;

fn json<V: Serialize>(value: &V) -> Answer {
    Ok(serde_json::to_vec(value).expect("respuesta"))
}

fn token_hash(token: &str) -> String {
    encode_base64url(&blake3_256(&decode_base64url(token).expect("token")))
}

impl FakeServer {
    fn lose_answer(&self, method: SpaceMethod, path: &'static str) {
        self.lost.lock().unwrap().push((method, path));
    }

    fn refuse(&self, method: SpaceMethod, path: &'static str, status: u16, code: &'static str) {
        self.refused
            .lock()
            .unwrap()
            .push((method, path, status, code));
    }

    fn handle(&self, request: &SpaceRequest) -> Answer {
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.as_str())
        };
        let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
        let number = |name: &str| -> Option<u64> {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(key, _)| *key == name)
                .and_then(|(_, value)| value.parse().ok())
        };
        let parts: Vec<&str> = path.trim_start_matches("/v1/spaces").split('/').collect();
        let mut spaces = self.spaces.lock().unwrap();

        if parts.len() == 1 {
            let body: CreateSpaceRequest = serde_json::from_slice(&request.body).expect("alta");
            let state = SpaceState::from_genesis(&body.genesis).map_err(|_| (400, "invalid"))?;
            spaces
                .entry(state.space_id.clone())
                .or_insert_with(|| FakeSpace {
                    events: vec![body.genesis],
                    state,
                    recipes: BTreeMap::new(),
                    last_change: 0,
                    requests: BTreeMap::new(),
                    rejected: BTreeSet::new(),
                });
            return Ok(Vec::new());
        }

        let has_invite = |space: &FakeSpace| {
            header(SPACE_INVITE_HEADER).is_some_and(|token| {
                space
                    .state
                    .invite
                    .as_ref()
                    .is_some_and(|invite| invite.token_hash_b64 == token_hash(token))
            }) && !space.state.closed
        };
        let Some(space) = spaces.get_mut(parts[1]) else {
            return Err(if header(SPACE_INVITE_HEADER).is_some() {
                (404, "invite_not_found")
            } else {
                (403, "space_access_denied")
            });
        };
        let token = header(SPACE_TOKEN_HEADER).map(token_hash);
        let member = header(SPACE_MEMBER_HEADER).filter(|id| {
            space.state.members.get(*id).is_some_and(|member| {
                Some(&member.card.keys.access_token_hash_b64) == token.as_ref()
            })
        });
        let require_active = |space: &FakeSpace| -> Result<String, (u16, &'static str)> {
            let id = member.ok_or((403, "space_access_denied"))?;
            if space.state.closed {
                return Err((410, "space_closed"));
            }
            space
                .state
                .active_member(id)
                .map(|_| id.to_string())
                .ok_or((403, "space_member_inactive"))
        };

        match (request.method, &parts[2..]) {
            (SpaceMethod::Get, ["invite"]) => {
                if !has_invite(space) {
                    return Err((404, "invite_not_found"));
                }
                json(&SpaceInviteResponse {
                    info_b64: space.state.invite.as_ref().unwrap().info_b64.clone(),
                })
            }
            (SpaceMethod::Put, ["requests", id]) => {
                if !has_invite(space) {
                    return Err((404, "invite_not_found"));
                }
                if space.rejected.contains(*id) {
                    return Err((409, "space_request_rejected"));
                }
                if space.state.members.contains_key(*id) {
                    return Err((409, "space_request_conflict"));
                }
                let body: PutJoinRequest = serde_json::from_slice(&request.body).expect("petición");
                space.requests.insert(
                    id.to_string(),
                    (body.sealed_b64, body.access_token_hash_b64),
                );
                json(&JoinStatusResponse {
                    status: JoinStatus::Waiting,
                })
            }
            (SpaceMethod::Get, ["requests", id]) => {
                let status = if space.state.members.contains_key(*id) {
                    JoinStatus::Admitted
                } else if space.rejected.contains(*id) {
                    JoinStatus::Rejected
                } else if space.requests.contains_key(*id) {
                    JoinStatus::Waiting
                } else {
                    return Err((404, "space_request_not_found"));
                };
                json(&JoinStatusResponse { status })
            }
            (SpaceMethod::Delete, ["requests", id]) => {
                let own = header(SPACE_MEMBER_HEADER).is_none_or(|member| member == *id);
                if !own {
                    let admin = require_active(space)?;
                    if !space.state.is_admin(&admin) {
                        return Err((403, "space_not_allowed"));
                    }
                }
                space
                    .requests
                    .remove(*id)
                    .ok_or((404, "space_request_not_found"))?;
                if !own {
                    space.rejected.insert(id.to_string());
                }
                Ok(Vec::new())
            }
            (SpaceMethod::Get, ["requests"]) => {
                let admin = require_active(space)?;
                if !space.state.is_admin(&admin) {
                    return Err((403, "space_not_allowed"));
                }
                json(&JoinRequestsResponse {
                    requests: space
                        .requests
                        .iter()
                        .map(|(id, (sealed, _))| PendingJoinRequest {
                            member_id: id.clone(),
                            sealed_b64: sealed.clone(),
                            created_at_unix: 0,
                        })
                        .collect(),
                })
            }
            (SpaceMethod::Post, ["events"]) => {
                let signer = require_active(space)?;
                let event: SignedSpaceEvent =
                    serde_json::from_slice(&request.body).expect("apunte");
                let body = event.parse_body().map_err(|_| (400, "invalid"))?;
                if body.seq != space.state.seq + 1
                    || body.prev_hash_b64 != space.state.head_hash_b64
                {
                    return Err((409, "space_conflict"));
                }
                assert_eq!(body.signer, signer);
                let invite_before = space.state.invite.clone();
                space
                    .state
                    .apply(&event)
                    .map_err(|_| (403, "space_not_allowed"))?;
                if space.state.invite != invite_before {
                    space.requests.clear();
                }
                let members = &space.state.members;
                space.requests.retain(|id, _| !members.contains_key(id));
                space.events.push(event);
                Ok(Vec::new())
            }
            (SpaceMethod::Get, ["changes"]) => {
                let id = member.ok_or((403, "space_access_denied"))?;
                // Páginas pequeñas, para probar que se piden todas.
                let limit = 3;
                let after = number("events_after").unwrap() as usize;
                // Quien ya no está recibe los apuntes hasta su baja.
                let last = space
                    .events
                    .iter()
                    .position(|event| {
                        let body = event.parse_body().unwrap();
                        use recetario_crypto::spaces::SpaceAction::{Leave, Remove};
                        match body.action {
                            Leave {} => body.signer == id,
                            Remove { member_id, .. } => member_id == id,
                            _ => false,
                        }
                    })
                    .map_or(space.events.len(), |index| index + 1);
                let events: Vec<_> = space.events[after.min(last)..last]
                    .iter()
                    .take(limit)
                    .cloned()
                    .collect();
                if after + events.len() < last {
                    return json(&SpaceChangesResponse {
                        events,
                        recipes: Vec::new(),
                        more: true,
                        pending_requests: 0,
                    });
                }
                let cursor = number("recipes_after").unwrap();
                let mut recipes: Vec<SpaceRecipeChange> = space
                    .recipes
                    .values()
                    .filter(|(change, ..)| *change > cursor)
                    .map(|(change, recipe, blob)| SpaceRecipeChange {
                        change: *change,
                        recipe: recipe.clone(),
                        size_bytes: blob.len() as u64,
                    })
                    .collect();
                recipes.sort_by_key(|recipe| recipe.change);
                if space.state.active_member(id).is_none() || space.state.closed {
                    recipes.clear();
                }
                let more = recipes.len() > limit;
                recipes.truncate(limit);
                json(&SpaceChangesResponse {
                    events,
                    recipes,
                    more,
                    pending_requests: 0,
                })
            }
            (SpaceMethod::Put, ["recipes", recipe_id]) => {
                let signer = require_active(space)?;
                let (recipe, blob) = decode_space_recipe_body(&request.body).expect("receta");
                let previous = space
                    .recipes
                    .get(*recipe_id)
                    .map(|(_, recipe, _)| recipe.parse_header().unwrap());
                let sent = recipe.parse_header().map_err(|_| (400, "invalid"))?;
                if previous.as_ref().is_some_and(|header| header.deleted) {
                    return Err((409, "space_recipe_retired"));
                }
                if sent.version != previous.as_ref().map_or(0, |header| header.version) + 1 {
                    return Err((409, "space_conflict"));
                }
                if !sent.deleted && sent.epoch != space.state.epoch {
                    return Err((409, "space_epoch_outdated"));
                }
                if sent.signer != sent.author && !space.state.is_admin(&signer) {
                    return Err((403, "space_not_allowed"));
                }
                space
                    .state
                    .verify_recipe(&recipe, previous.as_ref())
                    .map_err(|_| (403, "space_not_allowed"))?;
                assert_eq!((sent.signer, sent.recipe_id.as_str()), (signer, *recipe_id));
                space.last_change += 1;
                space.recipes.insert(
                    recipe_id.to_string(),
                    (space.last_change, recipe, blob.to_vec()),
                );
                Ok(Vec::new())
            }
            (SpaceMethod::Get, ["recipes", recipe_id, "blob"]) => {
                require_active(space)?;
                space
                    .recipes
                    .get(*recipe_id)
                    .filter(|(_, recipe, _)| {
                        let header = recipe.parse_header().unwrap();
                        !header.deleted && Some(header.version) == number("version")
                    })
                    .map(|(.., blob)| blob.clone())
                    .ok_or((404, "space_blob_not_found"))
            }
            other => panic!("ruta desconocida: {other:?}"),
        }
    }
}

/// Conexión de un móvil con el servidor.
#[derive(Clone)]
struct Link {
    server: Arc<FakeServer>,
    offline: Arc<AtomicBool>,
}

impl SpaceTransport for Link {
    async fn send(
        &self,
        _base_url: &str,
        request: SpaceRequest,
    ) -> Result<SpaceResponse, TransportError> {
        // Cede el turno, como haría una petición real.
        tokio::task::yield_now().await;
        if self.offline.load(Ordering::SeqCst) {
            return Err(TransportError::NotSent);
        }
        self.server
            .received
            .lock()
            .unwrap()
            .push((request.path.clone(), request.body.clone()));
        let refused = {
            let mut refused = self.server.refused.lock().unwrap();
            refused
                .iter()
                .position(|(method, path, ..)| {
                    *method == request.method && request.path.contains(path)
                })
                .map(|index| refused.remove(index))
        };
        let answer = match refused {
            Some((_, _, status, code)) => Err((status, code)),
            None => self.server.handle(&request),
        };
        let mut lost = self.server.lost.lock().unwrap();
        if let Some(index) = lost
            .iter()
            .position(|(method, path)| *method == request.method && request.path.contains(path))
        {
            lost.remove(index);
            return Err(TransportError::NoAnswer);
        }
        Ok(match answer {
            Ok(body) => SpaceResponse { status: 200, body },
            Err((status, code)) => SpaceResponse {
                status,
                body: serde_json::to_vec(&serde_json::json!({ "error": code, "detail": "" }))
                    .unwrap(),
            },
        })
    }
}

// ---------------------------------------------------------------------------
// Móviles
// ---------------------------------------------------------------------------

struct Phone {
    core: TauriCoreState,
    spaces: Spaces<Link>,
    offline: Arc<AtomicBool>,
}

impl Phone {
    fn new(server: &Arc<FakeServer>) -> Self {
        let core = TauriCoreState::new_in_memory_seeded().expect("móvil");
        let offline = Arc::new(AtomicBool::new(false));
        let link = Link {
            server: server.clone(),
            offline: offline.clone(),
        };
        Self {
            spaces: Spaces::new(core.clone(), link),
            core,
            offline,
        }
    }

    fn set_offline(&self, offline: bool) {
        self.offline.store(offline, Ordering::SeqCst);
    }

    async fn sync(&self) {
        assert!(!self.spaces.sync().await.expect("sincronizar").offline);
    }

    /// Receta nueva con un título propio.
    fn write(&self, title: &str) -> RecipeCardDto {
        let mut doc = self.core.list_recipes().unwrap()[0].doc.rekeyed_copy();
        doc.title = title.to_string();
        self.core.save_recipe(doc, SourceType::Manual).unwrap()
    }

    fn rename(&self, recipe_id: &str, title: &str) {
        let mut doc = self.card(recipe_id).unwrap().doc;
        doc.title = title.to_string();
        self.core.update_recipe(doc).unwrap();
    }

    fn card(&self, recipe_id: &str) -> Option<RecipeCardDto> {
        self.core
            .list_recipes()
            .unwrap()
            .into_iter()
            .find(|card| card.doc.id == recipe_id)
    }

    fn in_space(&self, space_id: &str) -> Vec<RecipeCardDto> {
        let mut cards: Vec<_> = self
            .core
            .list_recipes()
            .unwrap()
            .into_iter()
            .filter(|card| card.spaces.iter().any(|mark| mark.space_id == space_id))
            .collect();
        cards.sort_by(|a, b| a.doc.title.cmp(&b.doc.title));
        cards
    }

    fn titles(&self, space_id: &str) -> Vec<String> {
        self.in_space(space_id)
            .into_iter()
            .map(|card| card.doc.title)
            .collect()
    }

    fn view(&self, space_id: &str) -> SpaceDto {
        self.core
            .list_spaces()
            .unwrap()
            .into_iter()
            .find(|space| space.space_id == space_id)
            .expect("buzón en la lista")
    }

    fn member(&self, space_id: &str, name: &str) -> String {
        self.view(space_id)
            .members
            .into_iter()
            .find(|member| member.name == name)
            .expect("persona en el buzón")
            .member_id
    }

    fn notices(&self) -> Vec<(SpaceNoticeKind, Option<String>, u32)> {
        self.core
            .list_space_notices()
            .unwrap()
            .into_iter()
            .map(|notice| (notice.kind, notice.person, notice.count))
            .collect()
    }

    fn has_notice(&self, kind: SpaceNoticeKind) -> bool {
        self.notices().iter().any(|(found, ..)| *found == kind)
    }
}

async fn join(admin: &Phone, guest: &Phone, space_id: &str, name: &str) {
    let link = admin.spaces.invite_link(space_id).await.expect("enlace");
    let waiting = guest.spaces.request_join(&link, name).await.expect("pedir");
    assert_eq!(waiting.status, SpaceStatus::Waiting);
    admin.sync().await;
    let request = admin
        .view(space_id)
        .requests
        .into_iter()
        .find(|request| request.name == name)
        .expect("petición");
    admin
        .spaces
        .admit(space_id, &request.member_id)
        .await
        .expect("aceptar");
    guest.sync().await;
    assert_eq!(guest.view(space_id).status, SpaceStatus::Active);
}

/// Ana crea el buzón y acepta a Luis.
async fn two_phones() -> (Arc<FakeServer>, Phone, Phone, String) {
    let server = Arc::new(FakeServer::default());
    let (ana, luis) = (Phone::new(&server), Phone::new(&server));
    let space = ana.spaces.create("Familia", "Ana").await.expect("crear");
    join(&ana, &luis, &space.space_id, "Luis").await;
    (server, ana, luis, space.space_id)
}

fn code(err: TauriBoundaryError) -> String {
    match err {
        TauriBoundaryError::Sharing { code, .. } => code,
        other => panic!("se esperaba un fallo con frase: {other:?}"),
    }
}

/// Foto JPEG de verdad: la de un buzón se vuelve a comprimir.
fn photo() -> String {
    use base64::Engine as _;
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(64, 48, image::Rgb([200, 60, 30]))
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
    )
}

// ---------------------------------------------------------------------------
// Entrar en un buzón
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_guest_waits_is_admitted_and_receives_everything_without_notices() {
    let server = Arc::new(FakeServer::default());
    let (ana, luis) = (Phone::new(&server), Phone::new(&server));
    let space = ana
        .spaces
        .create("  Familia   Pérez ", "Ana")
        .await
        .unwrap();
    assert_eq!(space.name, "Familia Pérez");
    assert!(space.admin && space.can_close && !space.last_admin);
    let id = space.space_id;
    for n in 0..7 {
        let recipe = ana.write(&format!("Receta {n}"));
        ana.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    }

    let link = ana.spaces.invite_link(&id).await.unwrap();
    assert_eq!(ana.spaces.invite_link(&id).await.unwrap(), link);
    let preview = luis
        .spaces
        .preview_invite(&format!("Entra aquí: {link}"))
        .await
        .unwrap();
    assert_eq!(
        (preview.space_name.as_str(), preview.invited_by.as_str()),
        ("Familia Pérez", "Ana")
    );
    assert_eq!(preview.status, None);

    luis.spaces.request_join(&link, "Luis").await.unwrap();
    luis.sync().await;
    assert_eq!(luis.view(&id).status, SpaceStatus::Waiting);
    assert!(luis.titles(&id).is_empty());

    ana.sync().await;
    assert_eq!(
        ana.notices(),
        vec![(SpaceNoticeKind::JoinRequest, Some("Luis".to_string()), 1)]
    );
    let member_id = ana.view(&id).requests[0].member_id.clone();
    ana.spaces.admit(&id, &member_id).await.unwrap();
    assert!(ana.view(&id).requests.is_empty() && ana.notices().is_empty());

    luis.sync().await;
    assert_eq!(luis.titles(&id).len(), 7);
    // Lo que ya estaba al entrar no produce avisos.
    assert_eq!(luis.notices(), vec![(SpaceNoticeKind::Admitted, None, 1)]);
    let view = luis.view(&id);
    assert!(!view.admin && !view.can_close);
    let people: Vec<_> = view
        .members
        .iter()
        .map(|m| (m.name.as_str(), m.admin, m.founder, m.me))
        .collect();
    assert_eq!(
        people,
        vec![("Ana", true, true, false), ("Luis", false, false, true)]
    );
    let card = luis.in_space(&id).remove(0);
    assert!(card.read_only && !card.spaces[0].mine && !card.spaces[0].can_retire);
    assert_eq!(card.spaces[0].author_name, "Ana");
    assert!(ana.view(&id).last_admin);
}

#[tokio::test]
async fn a_rejected_guest_can_ask_again_with_a_new_link() {
    let server = Arc::new(FakeServer::default());
    let (ana, luis) = (Phone::new(&server), Phone::new(&server));
    let id = ana.spaces.create("Familia", "Ana").await.unwrap().space_id;
    let link = ana.spaces.invite_link(&id).await.unwrap();
    luis.spaces.request_join(&link, "Luis").await.unwrap();
    ana.sync().await;
    let member_id = ana.view(&id).requests[0].member_id.clone();
    ana.spaces.reject(&id, &member_id).await.unwrap();
    luis.sync().await;
    assert_eq!(luis.view(&id).status, SpaceStatus::Rejected);
    assert!(luis.has_notice(SpaceNoticeKind::Rejected));

    let renewed = ana.spaces.renew_invite(&id).await.unwrap();
    assert_ne!(renewed, link);
    assert_eq!(
        code(luis.spaces.preview_invite(&link).await.unwrap_err()),
        "space_invite_invalid"
    );
    join(&ana, &luis, &id, "Luis").await;
}

#[tokio::test]
async fn a_request_can_be_withdrawn_even_after_being_admitted() {
    let (_, ana, _, id) = two_phones().await;
    let eva = Phone::new(&ana.spaces.transport.server);
    let link = ana.spaces.invite_link(&id).await.unwrap();
    eva.spaces.request_join(&link, "Eva").await.unwrap();
    eva.spaces.cancel_join(&id).await.unwrap();
    assert!(eva.core.list_spaces().unwrap().is_empty());
    ana.sync().await;
    assert!(ana.view(&id).requests.is_empty());

    eva.spaces.request_join(&link, "Eva").await.unwrap();
    ana.sync().await;
    let member_id = ana.view(&id).requests[0].member_id.clone();
    ana.spaces.admit(&id, &member_id).await.unwrap();
    eva.spaces.cancel_join(&id).await.unwrap();
    assert!(eva.core.list_spaces().unwrap().is_empty());
    ana.sync().await;
    assert_eq!(ana.view(&id).members.len(), 2);
}

#[tokio::test]
async fn lost_answers_do_not_duplicate_anything() {
    let server = Arc::new(FakeServer::default());
    let (ana, luis) = (Phone::new(&server), Phone::new(&server));

    // Se pierde la respuesta de crear: se repite el mismo buzón.
    server.lose_answer(SpaceMethod::Post, "/v1/spaces");
    let id = ana.spaces.create("Familia", "Ana").await.unwrap().space_id;
    // Se pierden las dos: no se sabe si existe, y repetirlo termina el mismo.
    server.lose_answer(SpaceMethod::Post, "/v1/spaces");
    server.lose_answer(SpaceMethod::Post, "/v1/spaces");
    assert_eq!(
        code(ana.spaces.create("Amigos", "Ana").await.unwrap_err()),
        "space_unconfirmed"
    );
    assert_eq!(ana.core.list_spaces().unwrap().len(), 1);
    ana.spaces.create("Amigos", "Ana").await.unwrap();
    assert_eq!(server.spaces.lock().unwrap().len(), 2);

    server.lose_answer(SpaceMethod::Post, "/events");
    let link = ana.spaces.invite_link(&id).await.unwrap();
    server.lose_answer(SpaceMethod::Put, "/requests/");
    luis.spaces.request_join(&link, "Luis").await.unwrap();
    ana.sync().await;
    let member_id = ana.view(&id).requests[0].member_id.clone();
    server.lose_answer(SpaceMethod::Post, "/events");
    ana.spaces.admit(&id, &member_id).await.unwrap();
    luis.sync().await;
    assert_eq!(luis.view(&id).members.len(), 2);

    // Se pierde la respuesta de subir una receta y la de corregirla.
    let recipe = ana.write("Paella");
    server.lose_answer(SpaceMethod::Put, "/recipes/");
    ana.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    assert_eq!(ana.view(&id).unsent_changes, 1);
    ana.sync().await;
    assert_eq!(ana.view(&id).unsent_changes, 0);
    ana.rename(&recipe.doc.id, "Paella de verduras");
    server.lose_answer(SpaceMethod::Put, "/recipes/");
    let _ = ana.spaces.push_all().await;
    ana.rename(&recipe.doc.id, "Paella valenciana");
    ana.sync().await;
    luis.sync().await;
    assert_eq!(luis.titles(&id), ["Paella valenciana"]);
    let versions: Vec<u64> = server.spaces.lock().unwrap()[&id]
        .recipes
        .values()
        .map(|(_, recipe, _)| recipe.parse_header().unwrap().version)
        .collect();
    assert_eq!(versions, [3]);

    // Sacar a alguien cambia la clave: si se pierde la respuesta, llega con el propio apunte.
    server.lose_answer(SpaceMethod::Post, "/events");
    ana.spaces
        .remove(&id, &ana.member(&id, "Luis"))
        .await
        .unwrap();
    ana.rename(&recipe.doc.id, "Paella final");
    ana.sync().await;
    assert_eq!(ana.view(&id).unsent_changes, 0);
}

#[tokio::test]
async fn the_daily_creation_limit_leaves_nothing_behind() {
    let server = Arc::new(FakeServer::default());
    let ana = Phone::new(&server);
    server.refuse(
        SpaceMethod::Post,
        "/v1/spaces",
        429,
        "space_create_rate_limited",
    );
    assert_eq!(
        code(ana.spaces.create("Familia", "Ana").await.unwrap_err()),
        "space_create_rate_limited"
    );
    ana.set_offline(true);
    assert!(ana.spaces.create("Familia", "Ana").await.is_err());
    ana.set_offline(false);
    ana.sync().await;
    assert!(server.spaces.lock().unwrap().is_empty());
    assert!(ana.core.list_spaces().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Recetas
// ---------------------------------------------------------------------------

#[tokio::test]
async fn recipes_are_sent_corrected_and_retired() {
    let (server, ana, luis, id) = two_phones().await;
    let recipe = luis.write("Gazpacho");
    let rid = recipe.doc.id.clone();
    luis.core.attach_photo_data_url(&rid, photo()).unwrap();
    luis.core.set_family_rating(&rid, Some(5)).unwrap();
    luis.spaces.put_recipe(&rid, &id).await.unwrap();
    let mine = luis.card(&rid).unwrap();
    assert!(!mine.read_only && mine.spaces[0].mine && mine.spaces[0].can_retire);

    ana.sync().await;
    let card = ana.in_space(&id).remove(0);
    assert_eq!(card.doc.title, "Gazpacho");
    assert!(card.read_only && card.cover_data_url.is_some());
    // La valoración no se envía y cada móvil elige su identificador.
    assert_eq!(card.family_rating, None);
    assert_ne!(card.doc.id, rid);
    assert!(ana
        .notices()
        .contains(&(SpaceNoticeKind::NewRecipes, Some("Luis".to_string()), 1)));
    // Nada legible ha pasado por el servidor.
    for (path, body) in server.received.lock().unwrap().iter() {
        let text = String::from_utf8_lossy(body);
        assert!(!text.contains("Gazpacho") && !text.contains("Familia") && !path.contains(&rid));
    }

    // Al corregirla, quien la recibe conserva su valoración y la misma ficha.
    ana.core.set_family_rating(&card.doc.id, Some(3)).unwrap();
    luis.rename(&rid, "Gazpacho andaluz");
    assert_eq!(luis.view(&id).unsent_changes, 1);
    luis.sync().await;
    ana.sync().await;
    let corrected = ana.card(&card.doc.id).unwrap();
    assert_eq!(corrected.doc.title, "Gazpacho andaluz");
    assert_eq!(corrected.family_rating, Some(3));
    assert!(corrected.cover_data_url.is_some());

    luis.spaces.retire_recipe(&rid, &id).await.unwrap();
    assert!(luis.card(&rid).unwrap().spaces.is_empty());
    ana.sync().await;
    assert!(ana.card(&card.doc.id).is_none());
    assert_eq!(ana.view(&id).recipe_count, 0);
}

#[tokio::test]
async fn other_peoples_recipes_cannot_be_changed() {
    let (_, ana, luis, id) = two_phones().await;
    let recipe = ana.write("Lentejas");
    ana.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    luis.sync().await;
    let card = luis.in_space(&id).remove(0);
    let rid = card.doc.id.clone();

    let mut doc = card.doc.clone();
    doc.title = "Otra cosa".to_string();
    let attempts = [
        luis.core.update_recipe(doc.clone()).map(|_| ()),
        luis.core.save_recipe(doc, SourceType::Manual).map(|_| ()),
        luis.core
            .save_written_recipe(&luis.core.written_fields(&rid).unwrap(), Some(&rid))
            .map(|_| ()),
        luis.core.attach_photo_data_url(&rid, photo()).map(|_| ()),
        luis.core.delete_recipe(&rid),
        luis.spaces.put_recipe(&rid, &id).await,
    ];
    for attempt in attempts {
        assert_eq!(code(attempt.unwrap_err()), "read_only_recipe");
    }
    assert_eq!(
        code(luis.spaces.retire_recipe(&rid, &id).await.unwrap_err()),
        "space_not_allowed"
    );
    assert_eq!(luis.card(&rid).unwrap().doc, card.doc);
    assert!(luis.card(&rid).unwrap().cover_data_url.is_none());
    luis.core.mark_cooked(&rid).unwrap();

    // Las variantes son recetas propias.
    let variant = luis
        .core
        .save_variant_recipe(card.doc.clone(), "gluten_free", &[])
        .unwrap();
    assert!(!variant.read_only && variant.spaces.is_empty());

    // La copia es independiente: sigue igual aunque se retire la original.
    let copy_id = luis.core.save_space_recipe_copy(&rid).unwrap();
    assert_ne!(copy_id, rid);
    luis.rename(&copy_id, "Mis lentejas");
    ana.spaces.retire_recipe(&recipe.doc.id, &id).await.unwrap();
    luis.sync().await;
    assert!(luis.card(&rid).is_none());
    let copy = luis.card(&copy_id).unwrap();
    assert_eq!(copy.doc.title, "Mis lentejas");
    assert!(!copy.read_only && copy.spaces.is_empty());
    assert!(luis.card(&variant.doc.id).is_some());
}

#[tokio::test]
async fn a_copy_keeps_the_photo_after_the_original_is_gone() {
    let (_, ana, luis, id) = two_phones().await;
    let recipe = ana.write("Flan");
    ana.core
        .attach_photo_data_url(&recipe.doc.id, photo())
        .unwrap();
    ana.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    luis.sync().await;
    let copy_id = luis
        .core
        .save_space_recipe_copy(&luis.in_space(&id)[0].doc.id)
        .unwrap();
    luis.spaces.leave(&id).await.unwrap();
    assert!(luis.in_space(&id).is_empty());
    assert!(luis.card(&copy_id).unwrap().cover_data_url.is_some());
}

#[tokio::test]
async fn offline_changes_are_sent_later() {
    let (_, ana, luis, id) = two_phones().await;
    let (first, second) = (ana.write("Uno"), ana.write("Dos"));
    ana.spaces.put_recipe(&first.doc.id, &id).await.unwrap();

    ana.set_offline(true);
    ana.rename(&first.doc.id, "Uno corregido");
    ana.spaces.put_recipe(&second.doc.id, &id).await.unwrap();
    let third = ana.write("Tres");
    ana.spaces.put_recipe(&third.doc.id, &id).await.unwrap();
    ana.spaces.retire_recipe(&third.doc.id, &id).await.unwrap();
    assert!(ana.spaces.sync().await.unwrap().offline);
    assert_eq!(ana.view(&id).unsent_changes, 2);
    // Los cambios de personas sí necesitan conexión.
    assert_eq!(
        code(ana.spaces.rename(&id, "Otro").await.unwrap_err()),
        "offline"
    );

    ana.set_offline(false);
    ana.sync().await;
    assert_eq!(ana.view(&id).unsent_changes, 0);
    luis.sync().await;
    assert_eq!(luis.titles(&id), ["Dos", "Uno corregido"]);
}

#[tokio::test]
async fn one_recipe_in_two_spaces_has_two_marks_and_reaches_both() {
    let (server, ana, luis, family) = two_phones().await;
    let eva = Phone::new(&server);
    let friends = ana.spaces.create("Amigos", "Anita").await.unwrap();
    assert_ne!(friends.color, ana.view(&family).color);
    join(&ana, &eva, &friends.space_id, "Eva").await;

    let recipe = ana.write("Tortilla");
    let rid = recipe.doc.id.clone();
    for space in [&family, &friends.space_id] {
        ana.spaces.put_recipe(&rid, space).await.unwrap();
    }
    assert_eq!(ana.card(&rid).unwrap().spaces.len(), 2);
    assert_eq!(
        ana.core
            .list_recipes()
            .unwrap()
            .iter()
            .filter(|card| card.doc.title == "Tortilla")
            .count(),
        1
    );
    ana.rename(&rid, "Tortilla con cebolla");
    ana.sync().await;
    luis.sync().await;
    eva.sync().await;
    assert_eq!(luis.titles(&family), ["Tortilla con cebolla"]);
    assert_eq!(eva.titles(&friends.space_id), ["Tortilla con cebolla"]);
    assert_eq!(
        eva.in_space(&friends.space_id)[0].spaces[0].author_name,
        "Anita"
    );
    // Quien esté en los dos buzones no puede saber por el identificador que es la misma receta.
    let ids: Vec<String> = {
        let spaces = server.spaces.lock().unwrap();
        [&family, &friends.space_id]
            .iter()
            .map(|id| spaces[*id].recipes.keys().next().unwrap().clone())
            .collect()
    };
    assert_ne!(ids[0], ids[1]);

    // Al salir de uno, la receta propia sigue y conserva la otra marca.
    ana.spaces
        .set_admin(&family, &ana.member(&family, "Luis"), true)
        .await
        .unwrap();
    ana.spaces.leave(&family).await.unwrap();
    let card = ana.card(&rid).unwrap();
    assert!(!card.read_only);
    assert_eq!(card.spaces.len(), 1);
}

#[tokio::test]
async fn deleting_my_recipe_keeps_it_in_the_space() {
    let (_, ana, luis, id) = two_phones().await;
    let recipe = luis.write("Arroz");
    let rid = recipe.doc.id.clone();
    luis.spaces.put_recipe(&rid, &id).await.unwrap();
    luis.core.delete_recipe(&rid).unwrap();
    let card = luis.card(&rid).unwrap();
    assert!(card.read_only && card.spaces[0].mine && card.spaces[0].can_retire);
    ana.sync().await;
    assert_eq!(ana.titles(&id), ["Arroz"]);

    luis.spaces.retire_recipe(&rid, &id).await.unwrap();
    assert!(luis.card(&rid).is_none());
    ana.sync().await;
    assert!(ana.titles(&id).is_empty());
}

#[tokio::test]
async fn a_recipe_that_does_not_fit_is_not_left_pending() {
    let (server, ana, _, id) = two_phones().await;
    let recipe = ana.write("Cocido");
    server.refuse(SpaceMethod::Put, "/recipes/", 507, "space_recipes_full");
    assert_eq!(
        code(
            ana.spaces
                .put_recipe(&recipe.doc.id, &id)
                .await
                .unwrap_err()
        ),
        "space_recipes_full"
    );
    assert!(ana.card(&recipe.doc.id).unwrap().spaces.is_empty());
    assert_eq!(ana.view(&id).unsent_changes, 0);
}

// ---------------------------------------------------------------------------
// Personas
// ---------------------------------------------------------------------------

#[tokio::test]
async fn another_admin_can_admit_retire_and_take_over() {
    let (server, ana, luis, id) = two_phones().await;
    assert_eq!(
        code(ana.spaces.leave(&id).await.unwrap_err()),
        "space_last_admin"
    );
    assert_eq!(
        code(luis.spaces.invite_link(&id).await.unwrap_err()),
        "space_not_allowed"
    );
    ana.spaces
        .set_admin(&id, &ana.member(&id, "Luis"), true)
        .await
        .unwrap();
    luis.sync().await;
    assert!(luis.view(&id).admin);
    assert!(luis.has_notice(SpaceNoticeKind::BecameAdmin));

    let recipe = ana.write("Croquetas");
    ana.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    luis.sync().await;
    let foreign = luis.in_space(&id).remove(0);
    assert!(foreign.spaces[0].can_retire);
    luis.spaces
        .retire_recipe(&foreign.doc.id, &id)
        .await
        .unwrap();
    ana.sync().await;
    // A su autora le sigue quedando la receta, fuera del buzón.
    assert!(ana.card(&recipe.doc.id).unwrap().spaces.is_empty());

    let eva = Phone::new(&server);
    join(&luis, &eva, &id, "Eva").await;
    ana.sync().await;
    assert!(ana
        .notices()
        .contains(&(SpaceNoticeKind::MemberJoined, Some("Eva".to_string()), 1)));
    ana.spaces.leave(&id).await.unwrap();
    assert_eq!(ana.view(&id).status, SpaceStatus::Left);

    // Luis abre la clave nueva y todo sigue funcionando entre los que quedan.
    luis.sync().await;
    let state_epoch = server.spaces.lock().unwrap()[&id].state.epoch;
    assert_eq!(state_epoch, 2);
    let later = luis.write("Después de Ana");
    luis.spaces.put_recipe(&later.doc.id, &id).await.unwrap();
    eva.sync().await;
    assert_eq!(eva.titles(&id), ["Después de Ana"]);
    assert!(eva.has_notice(SpaceNoticeKind::MemberLeft));
}

#[tokio::test]
async fn a_removed_person_loses_the_recipes_of_others_and_keeps_their_own() {
    let (server, ana, luis, id) = two_phones().await;
    let eva = Phone::new(&server);
    join(&ana, &eva, &id, "Eva").await;
    let (hers, his) = (ana.write("De Ana"), luis.write("De Luis"));
    ana.spaces.put_recipe(&hers.doc.id, &id).await.unwrap();
    luis.spaces.put_recipe(&his.doc.id, &id).await.unwrap();
    luis.sync().await;
    assert_eq!(luis.titles(&id), ["De Ana", "De Luis"]);

    ana.spaces
        .remove(&id, &ana.member(&id, "Luis"))
        .await
        .unwrap();
    ana.rename(&hers.doc.id, "De Ana, después");
    ana.sync().await;
    // Luis cambia su receta antes de enterarse.
    luis.rename(&his.doc.id, "De Luis, cambiada");
    luis.sync().await;
    assert_eq!(luis.view(&id).status, SpaceStatus::Removed);
    assert!(luis.has_notice(SpaceNoticeKind::Removed));
    assert!(luis.titles(&id).is_empty());
    let kept = luis.card(&his.doc.id).unwrap();
    assert!(!kept.read_only && kept.doc.title == "De Luis, cambiada");

    eva.sync().await;
    assert_eq!(eva.titles(&id), ["De Ana, después", "De Luis"]);
    luis.core.forget_space(&id).unwrap();
    assert!(luis.core.list_spaces().unwrap().is_empty());
    // Puede volver con otra identidad.
    join(&ana, &luis, &id, "Luis").await;
    assert_eq!(luis.titles(&id).len(), 2);
}

#[tokio::test]
async fn closing_ends_the_space_for_everyone() {
    let (_, ana, luis, id) = two_phones().await;
    let recipe = ana.write("Natillas");
    ana.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    luis.sync().await;
    assert_eq!(
        code(luis.spaces.close(&id).await.unwrap_err()),
        "space_not_allowed"
    );
    assert_eq!(
        code(luis.core.forget_space(&id).unwrap_err()),
        "space_still_member"
    );
    ana.spaces.close(&id).await.unwrap();
    assert_eq!(ana.view(&id).status, SpaceStatus::Closed);
    assert!(ana.card(&recipe.doc.id).unwrap().spaces.is_empty());
    luis.sync().await;
    assert_eq!(luis.view(&id).status, SpaceStatus::Closed);
    assert!(luis.has_notice(SpaceNoticeKind::Closed) && luis.titles(&id).is_empty());
}

#[tokio::test]
async fn two_admins_changing_at_once_both_succeed() {
    let (_, ana, luis, id) = two_phones().await;
    ana.spaces
        .set_admin(&id, &ana.member(&id, "Luis"), true)
        .await
        .unwrap();
    luis.sync().await;
    // El móvil de Luis todavía no conoce el cambio de Ana.
    ana.spaces.rename(&id, "Los Pérez").await.unwrap();
    let link = luis.spaces.renew_invite(&id).await.unwrap();
    ana.sync().await;
    assert_eq!(ana.spaces.invite_link(&id).await.unwrap(), link);
    assert_eq!(luis.view(&id).name, "Los Pérez");

    let (a, b) = tokio::join!(
        ana.spaces.rename(&id, "Uno"),
        luis.spaces.rename(&id, "Dos")
    );
    a.unwrap();
    b.unwrap();
    ana.sync().await;
    luis.sync().await;
    assert_eq!(ana.view(&id).name, luis.view(&id).name);
}

#[tokio::test]
async fn a_broken_space_does_not_stop_the_others() {
    let (server, ana, luis, family) = two_phones().await;
    let friends = ana.spaces.create("Amigos", "Ana").await.unwrap().space_id;
    join(&ana, &luis, &friends, "Luis").await;
    let recipe = ana.write("Empanada");
    ana.spaces
        .put_recipe(&recipe.doc.id, &friends)
        .await
        .unwrap();
    // El servidor pierde el primer buzón: no se borra nada del móvil y el otro se sincroniza.
    server.spaces.lock().unwrap().remove(&family);
    luis.sync().await;
    assert_eq!(luis.titles(&friends), ["Empanada"]);
    assert_eq!(luis.view(&family).status, SpaceStatus::Active);
    // Aun así se puede salir de él.
    luis.spaces.leave(&family).await.unwrap();
    assert_eq!(luis.view(&family).status, SpaceStatus::Left);
}

#[tokio::test]
async fn a_server_that_swaps_the_log_is_not_believed() {
    let server = Arc::new(FakeServer::default());
    let (ana, luis) = (Phone::new(&server), Phone::new(&server));
    let id = ana.spaces.create("Familia", "Ana").await.unwrap().space_id;
    let other = ana.spaces.create("Falso", "Ana").await.unwrap().space_id;
    let link = ana.spaces.invite_link(&id).await.unwrap();
    luis.spaces.request_join(&link, "Luis").await.unwrap();
    ana.sync().await;
    let member_id = ana.view(&id).requests[0].member_id.clone();
    ana.spaces.admit(&id, &member_id).await.unwrap();
    {
        let mut spaces = server.spaces.lock().unwrap();
        let forged = spaces[&other].events[0].clone();
        spaces.get_mut(&id).unwrap().events[0] = forged;
    }
    luis.sync().await;
    assert_eq!(luis.view(&id).status, SpaceStatus::Waiting);
    assert!(luis.titles(&id).is_empty());
}

// ---------------------------------------------------------------------------
// Copias de seguridad y ordenador conectado
// ---------------------------------------------------------------------------

#[tokio::test]
async fn restoring_an_old_backup_catches_up_with_the_server() {
    let (_, ana, luis, id) = two_phones().await;
    let recipe = luis.write("Migas");
    let rid = recipe.doc.id.clone();
    luis.spaces.put_recipe(&rid, &id).await.unwrap();
    let backup = luis.core.export_encrypted_backup(None, 0).unwrap();
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&backup.bytes_b64)
        .unwrap();

    // Después de la copia pasan cosas en los dos móviles.
    luis.rename(&rid, "Migas con uvas");
    let later = luis.write("Posterior");
    luis.spaces.put_recipe(&later.doc.id, &id).await.unwrap();
    luis.sync().await;
    let hers = ana.write("De Ana");
    ana.spaces.put_recipe(&hers.doc.id, &id).await.unwrap();

    luis.core.restore_backup(&bytes, "").unwrap();
    assert_eq!(luis.titles(&id), ["Migas"]);
    luis.sync().await;
    assert_eq!(luis.titles(&id), ["De Ana", "Migas con uvas", "Posterior"]);
    let own: Vec<bool> = luis.in_space(&id).iter().map(|c| c.read_only).collect();
    assert_eq!(own, [true, false, false]);

    // Otra vez la copia antigua, y se corrige antes de sincronizar: la versión ya usada no lo impide.
    luis.core.restore_backup(&bytes, "").unwrap();
    luis.rename(&rid, "Migas de pastor");
    luis.sync().await;
    assert_eq!(luis.view(&id).unsent_changes, 0);
    ana.sync().await;
    assert_eq!(ana.titles(&id), ["De Ana", "Migas de pastor", "Posterior"]);
}

#[tokio::test]
async fn a_linked_computer_does_not_receive_other_peoples_recipes() {
    let (_, ana, luis, id) = two_phones().await;
    let recipe = ana.write("De Ana");
    ana.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    let mine = luis.write("De Luis");
    luis.spaces.put_recipe(&mine.doc.id, &id).await.unwrap();
    luis.sync().await;

    let session: wasm_web::WasmQrSessionStarted = serde_json::from_str(
        &wasm_web::begin_qr_web_session_core("qrs-buzones-01").expect("sesión"),
    )
    .unwrap();
    luis.core
        .confirm_web_pairing_with_device(&session.qr_uri, |_| Ok(()))
        .unwrap();
    let (_, approval, browser) = luis
        .core
        .prepare_web_qr_approval(
            &session.qr_uri,
            &decode_base64url(&session.xwing_pubkey_b64).unwrap(),
            "https://cocinametu.es",
            "Portátil",
        )
        .unwrap();
    let open = |blob: &[u8]| {
        let inner = luis.core.inner.lock().unwrap();
        let record = inner.linked_browsers.first().unwrap();
        recetario_crypto::open_sync_delta(
            &browser.channel_id,
            &record.sync_key,
            recetario_crypto::SyncSender::Mobile,
            blob,
        )
        .unwrap()
    };
    let snapshot = open(&decode_base64url(&approval.initial_sync_blob_b64.unwrap()).unwrap());
    let titles: Vec<&str> = snapshot
        .upserted_recipes
        .iter()
        .map(|entry| entry.recipe.title.as_str())
        .collect();
    assert!(titles.contains(&"De Luis") && !titles.contains(&"De Ana"));

    // Tampoco lo que llega o se corrige después. Lo que se borra de «mis recetas» se quita.
    let later = ana.write("Otra de Ana");
    ana.spaces.put_recipe(&later.doc.id, &id).await.unwrap();
    luis.sync().await;
    luis.core.delete_recipe(&mine.doc.id).unwrap();
    let delta = open(
        &luis
            .core
            .build_encrypted_delta_for_channel(&browser.channel_id)
            .unwrap(),
    );
    assert!(delta.upserted_recipes.is_empty());
    assert_eq!(delta.deleted_recipe_ids, [mine.doc.id]);
}

#[tokio::test]
async fn muted_spaces_only_announce_what_needs_an_answer() {
    let (server, ana, luis, id) = two_phones().await;
    ana.core.mute_space(&id, true).unwrap();
    let recipe = luis.write("Sopa");
    luis.spaces.put_recipe(&recipe.doc.id, &id).await.unwrap();
    let eva = Phone::new(&server);
    let link = ana.spaces.invite_link(&id).await.unwrap();
    eva.spaces.request_join(&link, "Eva").await.unwrap();
    ana.sync().await;
    assert_eq!(
        ana.notices(),
        vec![(SpaceNoticeKind::JoinRequest, Some("Eva".to_string()), 1)]
    );
    ana.core.mark_space_notices_seen().unwrap();
    assert!(ana
        .core
        .list_space_notices()
        .unwrap()
        .iter()
        .all(|notice| notice.seen));
}

#[tokio::test]
async fn the_keys_are_not_available_while_the_app_is_locked() {
    let (_, ana, _, id) = two_phones().await;
    ana.core.set_locked(true);
    assert!(ana.core.list_spaces().is_err());
    assert!(ana.spaces.sync().await.is_err());
    assert!(ana.spaces.invite_link(&id).await.is_err());
}

#[test]
fn the_invitation_says_which_server_has_the_space() {
    let rest = format!("/b/{}#{}", "A".repeat(22), "A".repeat(43));
    for (text, server) in [
        (
            format!("Entra aquí: https://recetas.example.org{rest}"),
            "https://recetas.example.org",
        ),
        // El botón «Abrir CocinameTu» de la web no lleva el servidor.
        (
            format!("cocinametu:/{rest}"),
            crate::sharing::DEFAULT_RELAY_BASE_URL,
        ),
    ] {
        let invite = super::read_invite(&text).expect("invitación");
        assert_eq!(invite.base_url, server);
    }
    assert!(super::read_invite(&format!("http://otro.example{rest}")).is_err());
}
