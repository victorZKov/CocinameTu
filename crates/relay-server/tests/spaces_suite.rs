//! Buzones compartidos (`/v1/spaces`, `BUZONES_SPEC.md` §5): el recorrido completo con identidades
//! reales, los permisos, los conflictos, los topes, el reinicio y la limpieza. Salvo lo que solo
//! existe en disco, cada prueba se repite con el almacén en memoria y con el de disco.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use recetario_crypto::space_wire::{
    encode_space_recipe_body, CreateSpaceRequest, JoinRequestsResponse, JoinStatus,
    JoinStatusResponse, PutJoinRequest, PutSpaceRecipeResponse, SpaceChangesResponse,
    SpaceInviteResponse, SpaceSeqResponse, SPACE_INVITE_HEADER, SPACE_MEMBER_HEADER,
    SPACE_TOKEN_HEADER,
};
use recetario_crypto::spaces::{
    generate_space_recipe_id, EpochKeys, InviteSecret, SignedSpaceEvent, SignedSpaceRecipe,
    SpaceAction, SpaceIdentity, SpaceRecipeHeader, SpaceState,
};
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    ShareBundleV1, SharedRecipeEntry, StepItem, MAX_COVER_WEBP_BYTES,
};
use recetario_relay_server::{
    build_relay_router, current_unix_seconds, ApiErrorBody, BlindStorage, FilesystemBlindStorage,
    InMemoryBlindStorage, IpRateLimiter, RelayAppState, SpaceLimits, DEFAULT_SPACES_PER_IP_PER_DAY,
    MAX_ENCRYPTED_BLOB_BYTES, SPACE_CREATION_WINDOW,
};
use tower::ServiceExt;

const DAY: i64 = 86_400;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        Self(std::env::temp_dir().join(format!("cocinametu_spaces_{label}_{}", new_uuid_v7())))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone)]
struct Relay {
    app: Router,
    storage: Arc<dyn BlindStorage>,
}

fn relay_over(storage: Arc<dyn BlindStorage>) -> Relay {
    let mut state = RelayAppState::with_storage(Arc::clone(&storage));
    state.rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    state.space_creation_limiter = Arc::new(IpRateLimiter::new(100_000, SPACE_CREATION_WINDOW));
    Relay {
        app: build_relay_router(state),
        storage,
    }
}

fn disk_relay(dir: &Path, limits: SpaceLimits) -> Relay {
    relay_over(Arc::new(
        FilesystemBlindStorage::new(dir)
            .expect("abrir almacén")
            .with_space_limits(limits),
    ))
}

fn relays(label: &str, limits: SpaceLimits) -> (Vec<Relay>, TempDir) {
    let dir = TempDir::new(label);
    let memory = relay_over(Arc::new(
        InMemoryBlindStorage::new().with_space_limits(limits),
    ));
    (vec![memory, disk_relay(&dir.0, limits)], dir)
}

type Reply = (StatusCode, HeaderMap, Bytes);

impl Relay {
    async fn send(
        &self,
        method: &str,
        uri: &str,
        headers: &[(&str, &str)],
        body: impl Into<Body>,
    ) -> Reply {
        let mut request = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = self
            .app
            .clone()
            .oneshot(request.body(body.into()).expect("petición"))
            .await
            .expect("respuesta");
        let (status, headers) = (response.status(), response.headers().clone());
        let body = to_bytes(response.into_body(), 64 * 1024 * 1024)
            .await
            .expect("cuerpo");
        if uri.starts_with("/v1/") {
            assert_eq!(headers["cache-control"], "no-store", "{method} {uri}");
        }
        (status, headers, body)
    }

    async fn as_member(
        &self,
        who: &SpaceIdentity,
        method: &str,
        uri: &str,
        body: impl Into<Body>,
    ) -> Reply {
        let token = who.access_token_b64();
        self.send(
            method,
            uri,
            &[
                (SPACE_MEMBER_HEADER, who.member_id()),
                (SPACE_TOKEN_HEADER, &token),
            ],
            body,
        )
        .await
    }

    async fn create(&self, genesis: &SignedSpaceEvent) -> Reply {
        let body = serde_json::to_vec(&CreateSpaceRequest {
            genesis: genesis.clone(),
        })
        .expect("json");
        self.send("POST", "/v1/spaces", &[], body).await
    }

    async fn event(&self, who: &SpaceIdentity, space: &str, event: &SignedSpaceEvent) -> Reply {
        let body = serde_json::to_vec(event).expect("json");
        self.as_member(who, "POST", &format!("/v1/spaces/{space}/events"), body)
            .await
    }

    async fn ask(
        &self,
        space: &str,
        secret: &InviteSecret,
        who: &SpaceIdentity,
        name: &str,
    ) -> Reply {
        let body = serde_json::to_vec(&PutJoinRequest {
            sealed_b64: secret.seal_request(space, who, name).expect("sellar"),
            access_token_hash_b64: who.public_keys().access_token_hash_b64,
        })
        .expect("json");
        self.send(
            "PUT",
            &format!("/v1/spaces/{space}/requests/{}", who.member_id()),
            &[(SPACE_INVITE_HEADER, &secret.token_b64())],
            body,
        )
        .await
    }

    async fn status(&self, space: &str, who: &SpaceIdentity) -> Reply {
        self.send(
            "GET",
            &format!("/v1/spaces/{space}/requests/{}", who.member_id()),
            &[(SPACE_TOKEN_HEADER, &who.access_token_b64())],
            Body::empty(),
        )
        .await
    }

    async fn requests(&self, space: &str, who: &SpaceIdentity) -> Reply {
        self.as_member(
            who,
            "GET",
            &format!("/v1/spaces/{space}/requests"),
            Body::empty(),
        )
        .await
    }

    async fn changes(&self, space: &str, who: &SpaceIdentity, query: &str) -> SpaceChangesResponse {
        json(
            self.as_member(
                who,
                "GET",
                &format!("/v1/spaces/{space}/changes{query}"),
                Body::empty(),
            )
            .await,
            StatusCode::OK,
        )
    }

    async fn put_recipe(
        &self,
        who: &SpaceIdentity,
        space: &str,
        recipe: &SignedSpaceRecipe,
        blob: &[u8],
    ) -> Reply {
        let id = recipe.parse_header().expect("cabecera").recipe_id;
        self.as_member(
            who,
            "PUT",
            &format!("/v1/spaces/{space}/recipes/{id}"),
            encode_space_recipe_body(recipe, blob).expect("cuerpo"),
        )
        .await
    }

    async fn blob(&self, who: &SpaceIdentity, space: &str, id: &str, query: &str) -> Reply {
        self.as_member(
            who,
            "GET",
            &format!("/v1/spaces/{space}/recipes/{id}/blob{query}"),
            Body::empty(),
        )
        .await
    }
}

#[track_caller]
fn json<T: serde::de::DeserializeOwned>(reply: Reply, expected: StatusCode) -> T {
    assert_eq!(
        reply.0,
        expected,
        "{}",
        String::from_utf8_lossy(&reply.2[..reply.2.len().min(300)])
    );
    serde_json::from_slice(&reply.2).expect("json")
}

#[track_caller]
fn fails(reply: Reply, status: StatusCode, code: &str) {
    let error: ApiErrorBody = json(reply, status);
    assert_eq!(error.error, code);
}

#[track_caller]
fn seq(reply: Reply) -> u64 {
    json::<SpaceSeqResponse>(reply, StatusCode::CREATED).seq
}

#[track_caller]
fn change(reply: Reply) -> u64 {
    json::<PutSpaceRecipeResponse>(reply, StatusCode::OK).change
}

#[track_caller]
fn join_status(reply: Reply) -> JoinStatus {
    json::<JoinStatusResponse>(reply, StatusCode::OK).status
}

fn bundle(title: &str, cover_webp: Option<Vec<u8>>) -> ShareBundleV1 {
    let doc = RecipeDocV1 {
        schema_version: 1,
        id: new_uuid_v7(),
        title: title.to_string(),
        author_note: None,
        servings_base: 4,
        prep_minutes: 20,
        cook_minutes: 35,
        difficulty: Difficulty::Medium,
        category: DishCategory::Dessert,
        flavors: FlavorProfile {
            sweet: 4,
            salty: 1,
            sour: 1,
            bitter: 0,
            umami: 0,
            spicy: 0,
        },
        ingredients: vec![IngredientItem {
            id: new_uuid_v7(),
            display_text: "250 g de harina de trigo".to_string(),
            canonical_food_id: None,
            quantity_value: Some(250.0),
            quantity_unit: Some("g".to_string()),
            normalized_grams: Some(250.0),
            scaling_mode: ScalingMode::Linear,
            optional: false,
        }],
        steps: vec![StepItem {
            step_number: 1,
            instruction: "Hornear 35 minutos a 180 ºC.".to_string(),
            timer_seconds: Some(2100),
            temperature_celsius: Some(180),
        }],
    };
    ShareBundleV1::pack(
        None,
        None,
        vec![SharedRecipeEntry { doc, cover_webp }],
        current_unix_seconds(),
    )
}

struct Person {
    identity: SpaceIdentity,
    keys: EpochKeys,
}

/// Buzón creado en el servidor por Victor, con el estado que tendría su móvil.
struct Space {
    relay: Relay,
    id: String,
    state: SpaceState,
    secret: InviteSecret,
    victor: Person,
}

fn now() -> i64 {
    current_unix_seconds()
}

impl Space {
    async fn new(relay: &Relay) -> Self {
        let victor = SpaceIdentity::generate().expect("identidad");
        let founded =
            SpaceState::found(&victor, "Familia Zaragoza", "Victor", now()).expect("crear");
        assert_eq!(seq(relay.create(&founded.event).await), 1);
        let mut state = founded.state;
        let (event, secret) = state
            .renew_invite(&victor, &founded.keys, now())
            .expect("invitar");
        let id = state.space_id.clone();
        assert_eq!(seq(relay.event(&victor, &id, &event).await), 2);
        Self {
            relay: relay.clone(),
            id,
            state,
            secret,
            victor: Person {
                identity: victor,
                keys: founded.keys,
            },
        }
    }

    /// Firma un cambio de Victor y lo envía.
    async fn victor_does(
        &mut self,
        sign: impl FnOnce(&mut SpaceState, &Person) -> SignedSpaceEvent,
    ) -> Reply {
        let event = sign(&mut self.state, &self.victor);
        self.relay
            .event(&self.victor.identity, &self.id, &event)
            .await
    }

    async fn join(&mut self, name: &str) -> Person {
        let identity = SpaceIdentity::generate().expect("identidad");
        let reply = self
            .relay
            .ask(&self.id, &self.secret, &identity, name)
            .await;
        assert_eq!(join_status(reply), JoinStatus::Waiting);
        let listed: JoinRequestsResponse = json(
            self.relay.requests(&self.id, &self.victor.identity).await,
            StatusCode::OK,
        );
        let pending = listed
            .requests
            .iter()
            .find(|request| request.member_id == identity.member_id())
            .expect("petición en la lista");
        let request = self
            .secret
            .open_request(&self.id, &pending.sealed_b64)
            .expect("leer petición");
        assert_eq!(request.name, name);
        let event = self
            .state
            .admit(&self.victor.identity, &self.victor.keys, &request, now())
            .expect("aceptar");
        seq(self
            .relay
            .event(&self.victor.identity, &self.id, &event)
            .await);
        let SpaceAction::Admit { grant_b64, .. } = event.parse_body().expect("cuerpo").action
        else {
            panic!("se esperaba un alta");
        };
        let keys = identity
            .open_key_grant(&self.id, &grant_b64)
            .expect("claves");
        Person { identity, keys }
    }

    fn seal(
        &self,
        who: &Person,
        id: &str,
        previous: Option<&SpaceRecipeHeader>,
        title: &str,
    ) -> (SignedSpaceRecipe, Vec<u8>) {
        self.state
            .seal_recipe(
                &who.identity,
                &who.keys,
                id,
                previous,
                &bundle(title, None),
                now(),
            )
            .expect("sellar")
    }

    /// Sube una receta nueva y devuelve su cabecera.
    async fn upload(&self, who: &Person, title: &str) -> SpaceRecipeHeader {
        let (signed, blob) = self.seal(who, &recipe_id(), None, title);
        change(
            self.relay
                .put_recipe(&who.identity, &self.id, &signed, &blob)
                .await,
        );
        signed.parse_header().expect("cabecera")
    }
}

fn recipe_id() -> String {
    generate_space_recipe_id().expect("id")
}

/// Estado que reconstruye un móvil con lo que entrega el servidor.
fn replay(events: &[SignedSpaceEvent]) -> SpaceState {
    let mut state = SpaceState::from_genesis(&events[0]).expect("primer apunte");
    for event in &events[1..] {
        state.apply(event).expect("apunte");
    }
    state
}

fn files_under(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .map(|entry| {
                if entry.path().is_dir() {
                    files_under(&entry.path())
                } else {
                    1
                }
            })
            .sum()
    })
}

#[tokio::test]
async fn a_family_shares_recipes_from_creation_to_closing() {
    let (relays, dir) = relays("recorrido", SpaceLimits::default());
    for relay in relays {
        let mut space = Space::new(&relay).await;
        let id = space.id.clone();

        let invite: SpaceInviteResponse = json(
            relay
                .send(
                    "GET",
                    &format!("/v1/spaces/{id}/invite"),
                    &[(SPACE_INVITE_HEADER, &space.secret.token_b64())],
                    Body::empty(),
                )
                .await,
            StatusCode::OK,
        );
        let info = space
            .secret
            .open_info(&id, &invite.info_b64)
            .expect("abrir invitación");
        assert_eq!(info.space_name, "Familia Zaragoza");

        let rosa = space.join("Rosa").await;
        let lola = space.join("Lola").await;
        assert_eq!(
            join_status(relay.status(&id, &rosa.identity).await),
            JoinStatus::Admitted
        );

        // Rosa sube una receta con foto del tamaño máximo y Lola la lee.
        let recipe = recipe_id();
        let cover = (0..MAX_COVER_WEBP_BYTES)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        let (v1, blob1) = space
            .state
            .seal_recipe(
                &rosa.identity,
                &rosa.keys,
                &recipe,
                None,
                &bundle("Flan", Some(cover)),
                now(),
            )
            .expect("sellar");
        assert_eq!(
            change(relay.put_recipe(&rosa.identity, &id, &v1, &blob1).await),
            1
        );
        let seen = relay.changes(&id, &lola.identity, "").await;
        assert!(!seen.more);
        assert_eq!(seen.pending_requests, 0);
        let lola_state = replay(&seen.events);
        assert_eq!(lola_state, space.state);
        assert_eq!(seen.recipes.len(), 1);
        assert_eq!(seen.recipes[0].size_bytes, blob1.len() as u64);
        let h1 = lola_state
            .verify_recipe(&seen.recipes[0].recipe, None)
            .expect("válida");
        let reply = relay.blob(&lola.identity, &id, &recipe, "?version=1").await;
        assert_eq!(reply.0, StatusCode::OK);
        let opened = h1.open_blob(&lola.keys, &reply.2).expect("abrir");
        assert_eq!(opened.recipes[0].doc.title, "Flan");

        // La corrección sustituye a la anterior, que deja de estar disponible.
        let (v2, blob2) = space.seal(&rosa, &recipe, Some(&h1), "Flan de huevo");
        assert_eq!(
            change(relay.put_recipe(&rosa.identity, &id, &v2, &blob2).await),
            2
        );
        fails(
            relay.blob(&lola.identity, &id, &recipe, "?version=1").await,
            StatusCode::NOT_FOUND,
            "space_blob_not_found",
        );
        assert_eq!(
            relay.blob(&lola.identity, &id, &recipe, "").await.2,
            blob2.as_slice()
        );
        let seen = relay
            .changes(&id, &lola.identity, "?events_after=4&recipes_after=1")
            .await;
        assert!(seen.events.is_empty());
        assert_eq!(seen.recipes.len(), 1);
        assert_eq!(seen.recipes[0].change, 2);

        // Victor, persona encargada, la quita. El identificador no se puede volver a usar.
        let h2 = v2.parse_header().expect("cabecera");
        let gone = space
            .state
            .retire_recipe(&space.victor.identity, &h2, now())
            .expect("quitar");
        assert_eq!(
            change(
                relay
                    .put_recipe(&space.victor.identity, &id, &gone, &[])
                    .await
            ),
            3
        );
        fails(
            relay.blob(&lola.identity, &id, &recipe, "").await,
            StatusCode::NOT_FOUND,
            "space_blob_not_found",
        );
        for previous in [None, Some(&h2)] {
            let (again, blob) = space.seal(&rosa, &recipe, previous, "Flan");
            fails(
                relay.put_recipe(&rosa.identity, &id, &again, &blob).await,
                StatusCode::CONFLICT,
                "space_recipe_retired",
            );
        }

        // Victor saca a Rosa; Lola sale y Victor cambia la clave.
        let kept = space.upload(&lola, "Gachas").await;
        let mut keys = None;
        let reply = space
            .victor_does(|state, victor| {
                let (event, next) = state
                    .remove(
                        &victor.identity,
                        &victor.keys,
                        rosa.identity.member_id(),
                        now(),
                    )
                    .expect("sacar");
                keys = Some(next);
                event
            })
            .await;
        let removal = seq(reply);
        space.victor.keys = keys.take().expect("claves");
        let leave = space.state.leave(&lola.identity, now()).expect("salir");
        seq(relay.event(&lola.identity, &id, &leave).await);
        let reply = space
            .victor_does(|state, victor| {
                let (event, next) = state
                    .rekey(&victor.identity, &victor.keys, now())
                    .expect("clave nueva");
                keys = Some(next);
                event
            })
            .await;
        seq(reply);
        space.victor.keys = keys.expect("claves");
        space.upload(&space.victor, "Migas").await;

        // Rosa solo recibe los apuntes hasta su baja.
        let seen = relay.changes(&id, &rosa.identity, "").await;
        assert_eq!(seen.events.len() as u64, removal);
        assert!(seen.recipes.is_empty() && !seen.more);
        assert!(replay(&seen.events)
            .active_member(rosa.identity.member_id())
            .is_none());

        // Las recetas de Lola siguen en el buzón, y al cerrarlo desaparecen los contenidos.
        assert_eq!(
            relay
                .blob(&space.victor.identity, &id, &kept.recipe_id, "")
                .await
                .0,
            StatusCode::OK
        );
        let reply = space
            .victor_does(|state, victor| state.close(&victor.identity, now()).expect("cerrar"))
            .await;
        seq(reply);
        let victor = &space.victor.identity;
        let seen = relay.changes(&id, victor, "").await;
        assert!(replay(&seen.events).closed && seen.recipes.is_empty());
        fails(
            relay.blob(victor, &id, &kept.recipe_id, "").await,
            StatusCode::GONE,
            "space_closed",
        );
        assert_eq!(files_under(&dir.0.join("spaces")), 0);

        // El resto se borra a los 30 días.
        let closed_at = now();
        let report = relay
            .storage
            .purge_expired(closed_at + 29 * DAY)
            .expect("purga");
        assert_eq!(report.spaces_removed, 0);
        assert!(relay.storage.used_bytes().expect("bytes") > 0);
        let report = relay
            .storage
            .purge_expired(closed_at + 31 * DAY)
            .expect("purga");
        assert_eq!(report.spaces_removed, 1);
        assert_eq!(relay.storage.used_bytes().expect("bytes"), 0);
        fails(
            relay
                .as_member(
                    victor,
                    "GET",
                    &format!("/v1/spaces/{id}/changes"),
                    Body::empty(),
                )
                .await,
            StatusCode::FORBIDDEN,
            "space_access_denied",
        );
    }
}

#[tokio::test]
async fn outsiders_get_the_same_answer_whether_the_space_exists_or_not() {
    let (relays, _dir) = relays("ajenos", SpaceLimits::default());
    for relay in relays {
        let mut space = Space::new(&relay).await;
        let rosa = space.join("Rosa").await;
        let recipe = space.upload(&rosa, "Flan").await.recipe_id;
        let outsider = SpaceIdentity::generate().expect("identidad");
        let missing = recipe_id();
        let event = serde_json::to_vec(
            &space
                .state
                .clone()
                .leave(&rosa.identity, now())
                .expect("apunte"),
        )
        .expect("json");
        let (signed, blob) = space.seal(&rosa, &recipe_id(), None, "Otra");
        let new_recipe = signed.parse_header().expect("cabecera").recipe_id;
        let recipe_body = encode_space_recipe_body(&signed, &blob).expect("cuerpo");

        let routes: [(&str, String, Vec<u8>); 7] = [
            ("GET", "changes".into(), vec![]),
            ("GET", "requests".into(), vec![]),
            ("GET", format!("recipes/{recipe}/blob"), vec![]),
            ("POST", "events".into(), event),
            ("PUT", format!("recipes/{new_recipe}"), recipe_body),
            (
                "DELETE",
                format!("requests/{}", rosa.identity.member_id()),
                vec![],
            ),
            ("GET", format!("requests/{}", outsider.member_id()), vec![]),
        ];
        let victor_id = space.victor.identity.member_id();
        for (method, path, body) in routes {
            // Alguien de fuera, un miembro real con el token de otra persona y sin cabeceras.
            let token = outsider.access_token_b64();
            for headers in [
                vec![
                    (SPACE_MEMBER_HEADER, outsider.member_id()),
                    (SPACE_TOKEN_HEADER, token.as_str()),
                ],
                vec![
                    (SPACE_MEMBER_HEADER, victor_id),
                    (SPACE_TOKEN_HEADER, token.as_str()),
                ],
                vec![],
            ] {
                let mut replies = Vec::new();
                for id in [&space.id, &missing] {
                    let (status, _, body) = relay
                        .send(
                            method,
                            &format!("/v1/spaces/{id}/{path}"),
                            &headers,
                            body.clone(),
                        )
                        .await;
                    assert!(
                        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
                        "{method} {path}: {status}"
                    );
                    replies.push((status, body));
                }
                assert_eq!(replies[0], replies[1], "{method} {path}");
            }
        }

        // Invitación: buzón inexistente, token equivocado, sin invitación y buzón cerrado.
        let bare = SpaceIdentity::generate().expect("identidad");
        let without_invite = SpaceState::found(&bare, "Otro", "Ana", now()).expect("crear");
        seq(relay.create(&without_invite.event).await);
        let mut closed = Space::new(&relay).await;
        seq(closed
            .victor_does(|state, victor| state.close(&victor.identity, now()).expect("cerrar"))
            .await);
        let mut answers = BTreeSet::new();
        for (id, secret) in [
            (&missing, &space.secret),
            (&space.id, &closed.secret),
            (&without_invite.state.space_id, &space.secret),
            (&closed.id, &closed.secret),
        ] {
            let reply = relay
                .send(
                    "GET",
                    &format!("/v1/spaces/{id}/invite"),
                    &[(SPACE_INVITE_HEADER, &secret.token_b64())],
                    Body::empty(),
                )
                .await;
            answers.insert(reply.2.to_vec());
            fails(reply, StatusCode::NOT_FOUND, "invite_not_found");
            let reply = relay.ask(id, secret, &outsider, "Paco").await;
            answers.insert(reply.2.to_vec());
            fails(reply, StatusCode::NOT_FOUND, "invite_not_found");
        }
        assert_eq!(answers.len(), 1);
    }
}

#[tokio::test]
async fn members_and_former_members_cannot_exceed_their_permissions() {
    let (relays, _dir) = relays("permisos", SpaceLimits::default());
    for relay in relays {
        let mut space = Space::new(&relay).await;
        let id = space.id.clone();
        let rosa = space.join("Rosa").await;
        let lola = space.join("Lola").await;
        let recipe = space.upload(&rosa, "Flan").await;

        fails(
            relay.requests(&id, &rosa.identity).await,
            StatusCode::FORBIDDEN,
            "space_not_allowed",
        );
        // Un apunte firmado por Victor no lo puede enviar Rosa.
        let rename = space
            .state
            .clone()
            .rename(&space.victor.identity, &space.victor.keys, "Otro", now())
            .expect("apunte");
        fails(
            relay.event(&rosa.identity, &id, &rename).await,
            StatusCode::FORBIDDEN,
            "space_signer_mismatch",
        );
        // Si cambia el contenido, la firma no vale.
        let mut forged = rename.clone();
        forged.body = forged
            .body
            .replace(space.victor.identity.member_id(), rosa.identity.member_id());
        fails(
            relay.event(&rosa.identity, &id, &forged).await,
            StatusCode::BAD_REQUEST,
            "space_event_invalid",
        );

        // Con la misma época, otra persona no puede subir una receta firmada por Rosa.
        let header = space.state.verify_recipe(
            &space
                .seal(&rosa, &recipe.recipe_id, Some(&recipe), "Flan")
                .0,
            Some(&recipe),
        );
        assert!(header.is_ok());
        let (v2, blob) = space.seal(&rosa, &recipe.recipe_id, Some(&recipe), "Flan");
        fails(
            relay.put_recipe(&lola.identity, &id, &v2, &blob).await,
            StatusCode::FORBIDDEN,
            "space_signer_mismatch",
        );

        // Lola firma una retirada siendo persona encargada y la envía cuando ya no lo es.
        let lola_id = lola.identity.member_id().to_string();
        for admin in [true, false] {
            if !admin {
                let late = space
                    .state
                    .retire_recipe(&lola.identity, &recipe, now())
                    .expect("firmar");
                seq(space
                    .victor_does(|state, victor| {
                        state
                            .set_admin(&victor.identity, &lola_id, false, now())
                            .expect("quitar cargo")
                    })
                    .await);
                fails(
                    relay.put_recipe(&lola.identity, &id, &late, &[]).await,
                    StatusCode::FORBIDDEN,
                    "space_not_allowed",
                );
            } else {
                seq(space
                    .victor_does(|state, victor| {
                        state
                            .set_admin(&victor.identity, &lola_id, true, now())
                            .expect("nombrar")
                    })
                    .await);
                assert_eq!(relay.requests(&id, &lola.identity).await.0, StatusCode::OK);
            }
        }

        // Lola sella con la clave vieja mientras sacan a Rosa.
        let (stale, stale_blob) = space.seal(&lola, &recipe_id(), None, "Gachas");
        let mut next = None;
        seq(space
            .victor_does(|state, victor| {
                let (event, keys) = state
                    .remove(
                        &victor.identity,
                        &victor.keys,
                        rosa.identity.member_id(),
                        now(),
                    )
                    .expect("sacar");
                next = Some(keys);
                event
            })
            .await);
        space.victor.keys = next.expect("claves");
        fails(
            relay
                .put_recipe(&lola.identity, &id, &stale, &stale_blob)
                .await,
            StatusCode::CONFLICT,
            "space_epoch_outdated",
        );

        // Rosa ya no puede leer ni escribir.
        for reply in [
            relay.put_recipe(&rosa.identity, &id, &v2, &blob).await,
            relay.blob(&rosa.identity, &id, &recipe.recipe_id, "").await,
            relay.requests(&id, &rosa.identity).await,
            relay.event(&rosa.identity, &id, &rename).await,
        ] {
            fails(reply, StatusCode::FORBIDDEN, "space_member_inactive");
        }
        // La última persona encargada no puede salir ni firmándolo a mano: el cliente ya lo impide.
        assert!(space
            .state
            .clone()
            .leave(&space.victor.identity, now())
            .is_err());
    }
}

#[tokio::test]
async fn requests_can_be_repeated_withdrawn_rejected_and_cancelled() {
    let (relays, _dir) = relays("peticiones", SpaceLimits::default());
    for relay in relays {
        let mut space = Space::new(&relay).await;
        let id = space.id.clone();
        let victor_changes = relay.changes(&id, &space.victor.identity, "").await;
        assert_eq!(victor_changes.pending_requests, 0);
        let paco = SpaceIdentity::generate().expect("identidad");
        let withdraw = |who: &SpaceIdentity| {
            let (relay, uri, token) = (
                relay.clone(),
                format!("/v1/spaces/{id}/requests/{}", who.member_id()),
                who.access_token_b64(),
            );
            async move {
                relay
                    .send(
                        "DELETE",
                        &uri,
                        &[(SPACE_TOKEN_HEADER, &token)],
                        Body::empty(),
                    )
                    .await
            }
        };

        // Repetirla con el mismo token la sustituye; con otro, no.
        for name in ["Pako", "Paco"] {
            join_status(relay.ask(&id, &space.secret, &paco, name).await);
        }
        let other = SpaceIdentity::generate().expect("identidad");
        let body = serde_json::to_vec(&PutJoinRequest {
            sealed_b64: space
                .secret
                .seal_request(&id, &other, "Otro")
                .expect("sellar"),
            access_token_hash_b64: other.public_keys().access_token_hash_b64,
        })
        .expect("json");
        let uri = format!("/v1/spaces/{id}/requests/{}", paco.member_id());
        fails(
            relay
                .send(
                    "PUT",
                    &uri,
                    &[(SPACE_INVITE_HEADER, &space.secret.token_b64())],
                    body,
                )
                .await,
            StatusCode::CONFLICT,
            "space_request_conflict",
        );
        let listed: JoinRequestsResponse = json(
            relay.requests(&id, &space.victor.identity).await,
            StatusCode::OK,
        );
        assert_eq!(listed.requests.len(), 1);
        let request = space
            .secret
            .open_request(&id, &listed.requests[0].sealed_b64)
            .expect("leer");
        assert_eq!(request.name, "Paco");
        let seen = relay.changes(&id, &space.victor.identity, "").await;
        assert_eq!(seen.pending_requests, 1);

        // Solo la retira quien la hizo.
        fails(
            relay
                .send(
                    "DELETE",
                    &uri,
                    &[(SPACE_TOKEN_HEADER, &other.access_token_b64())],
                    Body::empty(),
                )
                .await,
            StatusCode::NOT_FOUND,
            "space_request_not_found",
        );
        assert_eq!(withdraw(&paco).await.0, StatusCode::NO_CONTENT);
        fails(
            relay.status(&id, &paco).await,
            StatusCode::NOT_FOUND,
            "space_request_not_found",
        );

        // No aceptada: se sabe durante 30 días.
        join_status(relay.ask(&id, &space.secret, &paco, "Paco").await);
        for _ in 0..2 {
            let reply = relay
                .as_member(&space.victor.identity, "DELETE", &uri, Body::empty())
                .await;
            assert_eq!(reply.0, StatusCode::NO_CONTENT);
        }
        assert_eq!(
            join_status(relay.status(&id, &paco).await),
            JoinStatus::Rejected
        );
        fails(
            relay.ask(&id, &space.secret, &paco, "Paco").await,
            StatusCode::CONFLICT,
            "space_request_rejected",
        );
        relay
            .storage
            .purge_expired(now() + 29 * DAY)
            .expect("purga");
        assert_eq!(
            join_status(relay.status(&id, &paco).await),
            JoinStatus::Rejected
        );

        // Renovar el enlace borra las peticiones pendientes y anula el anterior.
        join_status(relay.ask(&id, &space.secret, &other, "Otro").await);
        let old = space.secret.clone();
        let mut new = None;
        seq(space
            .victor_does(|state, victor| {
                let (event, secret) = state
                    .renew_invite(&victor.identity, &victor.keys, now())
                    .expect("renovar");
                new = Some(secret);
                event
            })
            .await);
        space.secret = new.expect("secreto");
        fails(
            relay.status(&id, &other).await,
            StatusCode::NOT_FOUND,
            "space_request_not_found",
        );
        assert_eq!(
            join_status(relay.status(&id, &paco).await),
            JoinStatus::Rejected
        );
        fails(
            relay.ask(&id, &old, &other, "Otro").await,
            StatusCode::NOT_FOUND,
            "invite_not_found",
        );

        // Las peticiones caducan a los 30 días.
        join_status(relay.ask(&id, &space.secret, &other, "Otro").await);
        let report = relay
            .storage
            .purge_expired(now() + 31 * DAY)
            .expect("purga");
        assert_eq!(report.space_requests_removed, 2);
        assert_eq!(report.spaces_removed, 0);
        // Un miembro no vuelve a pedir la entrada con la misma identidad.
        let rosa = space.join("Rosa").await;
        fails(
            relay.ask(&id, &space.secret, &rosa.identity, "Rosa").await,
            StatusCode::CONFLICT,
            "space_request_conflict",
        );
    }
}

#[tokio::test]
async fn only_one_of_several_simultaneous_writers_wins() {
    let (relays, _dir) = relays("conflictos", SpaceLimits::default());
    for relay in relays {
        let space = Space::new(&relay).await;
        let id = space.id.clone();
        let victor = &space.victor;

        let events: Vec<_> = (0..6)
            .map(|n| {
                space
                    .state
                    .clone()
                    .rename(
                        &victor.identity,
                        &victor.keys,
                        &format!("Nombre {n}"),
                        now(),
                    )
                    .expect("apunte")
            })
            .collect();
        let replies = futures_util::future::join_all(
            events
                .iter()
                .map(|event| relay.event(&victor.identity, &id, event)),
        )
        .await;
        let won = replies
            .iter()
            .filter(|reply| reply.0 == StatusCode::CREATED)
            .count();
        assert_eq!(won, 1);
        for reply in replies {
            if reply.0 != StatusCode::CREATED {
                fails(reply, StatusCode::CONFLICT, "space_conflict");
            }
        }
        assert_eq!(
            relay.changes(&id, &victor.identity, "").await.events.len(),
            3
        );

        let first = space.upload(victor, "Flan").await;
        let sealed: Vec<_> = (0..4)
            .map(|n| space.seal(victor, &first.recipe_id, Some(&first), &format!("Flan {n}")))
            .collect();
        let replies = futures_util::future::join_all(
            sealed
                .iter()
                .map(|(recipe, blob)| relay.put_recipe(&victor.identity, &id, recipe, blob)),
        )
        .await;
        let winner = replies
            .iter()
            .position(|reply| reply.0 == StatusCode::OK)
            .expect("una gana");
        for (index, reply) in replies.into_iter().enumerate() {
            if index != winner {
                fails(reply, StatusCode::CONFLICT, "space_conflict");
            }
        }
        assert_eq!(
            relay
                .blob(&victor.identity, &id, &first.recipe_id, "?version=2")
                .await
                .2,
            sealed[winner].1.as_slice()
        );

        // Ni la primera versión puede ser la 2 ni se puede saltar un número.
        let skipped = SpaceRecipeHeader {
            version: 7,
            ..first.clone()
        };
        let (jump, blob) = space.seal(victor, &first.recipe_id, Some(&skipped), "Flan");
        fails(
            relay.put_recipe(&victor.identity, &id, &jump, &blob).await,
            StatusCode::CONFLICT,
            "space_conflict",
        );
        let unknown = SpaceRecipeHeader {
            recipe_id: recipe_id(),
            ..first.clone()
        };
        let (second, blob) = space.seal(victor, &unknown.recipe_id, Some(&unknown), "Flan");
        fails(
            relay
                .put_recipe(&victor.identity, &id, &second, &blob)
                .await,
            StatusCode::CONFLICT,
            "space_conflict",
        );

        // Crear dos veces con el mismo apunte no cambia nada; con otro, es un error.
        let genesis = relay
            .changes(&id, &victor.identity, "?limit=1")
            .await
            .events[0]
            .clone();
        assert_eq!(seq(relay.create(&genesis).await), 1);
    }
}

#[tokio::test]
async fn bad_or_oversized_recipes_are_rejected_and_leave_nothing_behind() {
    let (relays, dir) = relays("recetas", SpaceLimits::default());
    for relay in relays {
        let space = Space::new(&relay).await;
        let victor = &space.victor;
        let used = relay.storage.used_bytes().expect("bytes");
        let (signed, blob) = space.seal(victor, &recipe_id(), None, "Flan");
        fails(
            relay
                .put_recipe(
                    &victor.identity,
                    &space.id,
                    &signed,
                    &blob[..blob.len() - 1],
                )
                .await,
            StatusCode::BAD_REQUEST,
            "space_recipe_invalid",
        );
        fails(
            relay
                .put_recipe(
                    &victor.identity,
                    &space.id,
                    &signed,
                    &vec![0; MAX_ENCRYPTED_BLOB_BYTES + 1],
                )
                .await,
            StatusCode::PAYLOAD_TOO_LARGE,
            "space_recipe_too_large",
        );
        fails(
            relay
                .put_recipe(
                    &victor.identity,
                    &space.id,
                    &signed,
                    &vec![0; MAX_ENCRYPTED_BLOB_BYTES + 100_000],
                )
                .await,
            StatusCode::PAYLOAD_TOO_LARGE,
            "space_body_too_large",
        );
        // La cabecera firmada es de otra receta que la de la ruta.
        fails(
            relay
                .as_member(
                    &victor.identity,
                    "PUT",
                    &format!("/v1/spaces/{}/recipes/{}", space.id, recipe_id()),
                    encode_space_recipe_body(&signed, &blob).expect("cuerpo"),
                )
                .await,
            StatusCode::BAD_REQUEST,
            "space_recipe_invalid",
        );
        fails(
            relay
                .as_member(
                    &victor.identity,
                    "POST",
                    &format!("/v1/spaces/{}/events", space.id),
                    "no es json",
                )
                .await,
            StatusCode::BAD_REQUEST,
            "invalid_json",
        );
        assert_eq!(relay.storage.used_bytes().expect("bytes"), used);
        assert_eq!(files_under(&dir.0.join("spaces")), 0);
    }
}

#[tokio::test]
async fn changes_are_paged_without_gaps() {
    let (relays, _dir) = relays("paginas", SpaceLimits::default());
    for relay in relays {
        let mut space = Space::new(&relay).await;
        let rosa = space.join("Rosa").await;
        space.join("Lola").await;
        for n in 0..5 {
            space.upload(&rosa, &format!("Receta {n}")).await;
        }
        let (mut events, mut recipes) = (Vec::new(), Vec::new());
        let (mut after_event, mut after_recipe, mut pages) = (0, 0, 0);
        loop {
            let page = relay
                .changes(
                    &space.id,
                    &rosa.identity,
                    &format!("?limit=2&events_after={after_event}&recipes_after={after_recipe}"),
                )
                .await;
            pages += 1;
            assert!(page.events.len() <= 2 && page.recipes.len() <= 2);
            // Las recetas llegan cuando ya se tienen todos los apuntes.
            assert!(page.recipes.is_empty() || events.len() + page.events.len() == 4);
            after_event += page.events.len() as u64;
            after_recipe = page
                .recipes
                .last()
                .map_or(after_recipe, |recipe| recipe.change);
            events.extend(page.events);
            recipes.extend(page.recipes);
            if !page.more {
                break;
            }
        }
        assert_eq!(pages, 4);
        assert_eq!(replay(&events), space.state);
        assert_eq!(
            recipes.iter().map(|r| r.change).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        let all = relay
            .changes(&space.id, &rosa.identity, "?limit=100000")
            .await;
        assert_eq!((all.events.len(), all.recipes.len()), (4, 5));
        fails(
            relay
                .as_member(
                    &rosa.identity,
                    "GET",
                    &format!("/v1/spaces/{}/changes?limit=x", space.id),
                    Body::empty(),
                )
                .await,
            StatusCode::BAD_REQUEST,
            "invalid_query",
        );
    }
}

#[tokio::test]
async fn each_limit_has_its_own_error() {
    let full = StatusCode::INSUFFICIENT_STORAGE;
    let limits = SpaceLimits {
        max_spaces: 1,
        max_members: 2,
        max_recipes: 2,
        max_requests: 2,
        max_events: 4,
        ..SpaceLimits::default()
    };
    let (relays_small, _dir) = relays("topes", limits);
    for relay in relays_small {
        let mut space = Space::new(&relay).await;
        let id = space.id.clone();
        let second = SpaceState::found(&space.victor.identity, "Otro", "Victor", now())
            .expect("crear")
            .event;
        fails(relay.create(&second).await, full, "space_limit_reached");

        let guests: Vec<_> = (0..3)
            .map(|_| SpaceIdentity::generate().expect("identidad"))
            .collect();
        for guest in &guests[..2] {
            join_status(relay.ask(&id, &space.secret, guest, "Prima").await);
        }
        fails(
            relay.ask(&id, &space.secret, &guests[2], "Prima").await,
            full,
            "space_requests_full",
        );
        // Quien ya tiene una petición la puede repetir aunque no quepan más.
        join_status(relay.ask(&id, &space.secret, &guests[0], "Prima").await);

        let admit = |space: &Space, guest: &SpaceIdentity| {
            let request = space
                .secret
                .open_request(
                    &id,
                    &space
                        .secret
                        .seal_request(&id, guest, "Prima")
                        .expect("sellar"),
                )
                .expect("leer");
            let mut state = space.state.clone();
            let event = state
                .admit(&space.victor.identity, &space.victor.keys, &request, now())
                .expect("aceptar");
            (state, event)
        };
        let (state, event) = admit(&space, &guests[0]);
        seq(relay.event(&space.victor.identity, &id, &event).await);
        space.state = state;
        let (_, event) = admit(&space, &guests[1]);
        fails(
            relay.event(&space.victor.identity, &id, &event).await,
            full,
            "space_members_full",
        );

        let first = space.upload(&space.victor, "Uno").await;
        space.upload(&space.victor, "Dos").await;
        let (third, blob) = space.seal(&space.victor, &recipe_id(), None, "Tres");
        fails(
            relay
                .put_recipe(&space.victor.identity, &id, &third, &blob)
                .await,
            full,
            "space_recipes_full",
        );
        let gone = space
            .state
            .retire_recipe(&space.victor.identity, &first, now())
            .expect("quitar");
        change(
            relay
                .put_recipe(&space.victor.identity, &id, &gone, &[])
                .await,
        );
        change(
            relay
                .put_recipe(&space.victor.identity, &id, &third, &blob)
                .await,
        );

        // Con el registro lleno aún se puede sacar a alguien y cerrar.
        let rename = |state: &mut SpaceState, victor: &Person| {
            state
                .rename(&victor.identity, &victor.keys, "Nombre", now())
                .expect("apunte")
        };
        assert_eq!(seq(space.victor_does(rename).await), 4);
        let saved = space.state.clone();
        fails(space.victor_does(rename).await, full, "space_events_full");
        space.state = saved;
        let guest = guests[0].member_id().to_string();
        assert_eq!(
            seq(space
                .victor_does(|state, victor| {
                    state
                        .remove(&victor.identity, &victor.keys, &guest, now())
                        .expect("sacar")
                        .0
                })
                .await),
            5
        );
        seq(space
            .victor_does(|state, victor| state.close(&victor.identity, now()).expect("cerrar"))
            .await);
        // Un buzón cerrado deja su sitio a otro.
        seq(relay.create(&second).await);
    }
}

#[tokio::test]
async fn byte_limits_are_enforced_and_retiring_frees_space() {
    let full = StatusCode::INSUFFICIENT_STORAGE;
    for (limits, code) in [
        (
            SpaceLimits {
                max_space_bytes: 60_000,
                ..SpaceLimits::default()
            },
            "space_full",
        ),
        (
            SpaceLimits {
                max_total_bytes: 80_000,
                ..SpaceLimits::default()
            },
            "space_storage_full",
        ),
    ] {
        let (relays, _dir) = relays("bytes", limits);
        for relay in relays {
            let space = Space::new(&relay).await;
            let victor = &space.victor;
            let mut last = None;
            let rejected = loop {
                let (signed, blob) = space.seal(victor, &recipe_id(), None, "Flan");
                let reply = relay
                    .put_recipe(&victor.identity, &space.id, &signed, &blob)
                    .await;
                if reply.0 != StatusCode::OK {
                    break reply;
                }
                last = Some(signed.parse_header().expect("cabecera"));
            };
            fails(rejected, full, code);
            let used = relay.storage.used_bytes().expect("bytes");
            let gone = space
                .state
                .retire_recipe(&victor.identity, &last.expect("cabe alguna"), now())
                .expect("quitar");
            change(
                relay
                    .put_recipe(&victor.identity, &space.id, &gone, &[])
                    .await,
            );
            assert!(relay.storage.used_bytes().expect("bytes") < used);
        }
    }

    // La cuota total del servidor cuenta también los buzones, y con ella llena se puede cerrar.
    let dir = TempDir::new("cuota");
    let small = 40_000;
    for storage in [
        Arc::new(InMemoryBlindStorage::with_max_total_bytes(small)) as Arc<dyn BlindStorage>,
        Arc::new(FilesystemBlindStorage::with_max_total_bytes(&dir.0, small).expect("abrir")),
    ] {
        let relay = relay_over(storage);
        let mut space = Space::new(&relay).await;
        let left = small - relay.storage.used_bytes().expect("bytes");
        let reply = relay
            .send(
                "POST",
                "/v1/share",
                &[],
                vec![7_u8; usize::try_from(left).expect("tamaño") - 100],
            )
            .await;
        assert_eq!(reply.0, StatusCode::CREATED);
        fails(
            relay.send("POST", "/v1/share", &[], vec![7_u8; 200]).await,
            full,
            "storage_quota_exceeded",
        );
        let (signed, blob) = space.seal(&space.victor, &recipe_id(), None, "Flan");
        fails(
            relay
                .put_recipe(&space.victor.identity, &space.id, &signed, &blob)
                .await,
            full,
            "storage_quota_exceeded",
        );
        seq(space
            .victor_does(|state, victor| state.close(&victor.identity, now()).expect("cerrar"))
            .await);
    }
}

#[tokio::test]
async fn disk_storage_survives_a_restart_and_removes_orphan_files() {
    let dir = TempDir::new("reinicio");
    let relay = disk_relay(&dir.0, SpaceLimits::default());
    let mut space = Space::new(&relay).await;
    let rosa = space.join("Rosa").await;
    let kept = space.upload(&rosa, "Flan").await;
    let retired = space.upload(&rosa, "Gachas").await;
    let gone = space
        .state
        .retire_recipe(&rosa.identity, &retired, now())
        .expect("quitar");
    change(
        relay
            .put_recipe(&rosa.identity, &space.id, &gone, &[])
            .await,
    );
    let paco = SpaceIdentity::generate().expect("identidad");
    join_status(relay.ask(&space.id, &space.secret, &paco, "Paco").await);
    let before = relay.changes(&space.id, &rosa.identity, "").await;
    let blob = relay
        .blob(&rosa.identity, &space.id, &kept.recipe_id, "")
        .await
        .2;
    let used = relay.storage.used_bytes().expect("bytes");
    space.relay = relay_over(Arc::new(InMemoryBlindStorage::new()));
    drop(relay);

    let relay = disk_relay(&dir.0, SpaceLimits::default());
    space.relay = relay.clone();
    assert_eq!(relay.storage.used_bytes().expect("bytes"), used);
    assert_eq!(relay.changes(&space.id, &rosa.identity, "").await, before);
    assert_eq!(
        join_status(relay.status(&space.id, &paco).await),
        JoinStatus::Waiting
    );
    let (again, again_blob) = space.seal(&rosa, &retired.recipe_id, None, "Gachas");
    fails(
        relay
            .put_recipe(&rosa.identity, &space.id, &again, &again_blob)
            .await,
        StatusCode::CONFLICT,
        "space_recipe_retired",
    );
    // El registro continúa donde estaba.
    let (v2, blob2) = space.seal(&rosa, &kept.recipe_id, Some(&kept), "Flan de huevo");
    assert_eq!(
        change(
            relay
                .put_recipe(&rosa.identity, &space.id, &v2, &blob2)
                .await
        ),
        4
    );
    assert_ne!(blob, blob2);

    // Un corte entre escribir el fichero y confirmar deja un contenido sin fila y un temporal.
    let blobs = dir.0.join("spaces");
    assert_eq!(files_under(&blobs), 1);
    fs::create_dir_all(blobs.join("zz")).expect("directorio");
    fs::write(blobs.join("zz/zz00.bin"), b"huerfano").expect("huérfano");
    fs::write(blobs.join("zz/.zz01.bin.aa.tmp"), b"temporal").expect("temporal");
    // Recién escritos pueden ser de una subida en curso.
    let report = relay.storage.purge_expired(now()).expect("purga");
    assert_eq!(report.orphan_files_removed, 0);
    let report = relay.storage.purge_expired(now() + 7_200).expect("purga");
    assert_eq!(report.orphan_files_removed, 1);
    assert_eq!(report.stale_temp_files_removed, 1);
    assert_eq!(files_under(&blobs), 1);
    assert_eq!(
        relay
            .blob(&rosa.identity, &space.id, &kept.recipe_id, "?version=2")
            .await
            .2,
        blob2.as_slice()
    );
}

#[tokio::test]
async fn the_last_member_to_leave_closes_the_space() {
    let (relays, dir) = relays("ultimo", SpaceLimits::default());
    for relay in relays {
        let mut space = Space::new(&relay).await;
        space.upload(&space.victor, "Flan").await;
        seq(space
            .victor_does(|state, victor| state.leave(&victor.identity, now()).expect("salir"))
            .await);
        let seen = relay.changes(&space.id, &space.victor.identity, "").await;
        assert!(replay(&seen.events).closed && seen.recipes.is_empty());
        assert_eq!(files_under(&dir.0.join("spaces")), 0);
        let report = relay
            .storage
            .purge_expired(now() + 31 * DAY)
            .expect("purga");
        assert_eq!(report.spaces_removed, 1);
    }
}

#[tokio::test]
async fn write_routes_count_for_the_upload_limit() {
    let mut state = RelayAppState::new_in_memory();
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(1, Duration::from_secs(60)));
    let relay = Relay {
        storage: Arc::clone(&state.storage),
        app: build_relay_router(state),
    };
    let id = recipe_id();
    assert_eq!(
        relay.send("POST", "/v1/spaces", &[], "{}").await.0,
        StatusCode::BAD_REQUEST
    );
    for (method, uri) in [
        ("POST", "/v1/spaces".to_string()),
        ("POST", format!("/v1/spaces/{id}/events")),
        ("PUT", format!("/v1/spaces/{id}/requests/{id}")),
        ("PUT", format!("/v1/spaces/{id}/recipes/{id}")),
    ] {
        fails(
            relay.send(method, &uri, &[], "{}").await,
            StatusCode::TOO_MANY_REQUESTS,
            "upload_rate_limit_exceeded",
        );
    }
    fails(
        relay
            .send(
                "GET",
                &format!("/v1/spaces/{id}/changes"),
                &[],
                Body::empty(),
            )
            .await,
        StatusCode::FORBIDDEN,
        "space_access_denied",
    );
}

#[tokio::test]
async fn each_address_can_create_a_limited_number_of_spaces_per_day() {
    let mut state = RelayAppState::new_in_memory();
    state.trusted_proxy_hops = 1;
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    let relay = Relay {
        storage: Arc::clone(&state.storage),
        app: build_relay_router(state),
    };
    let genesis = || {
        let who = SpaceIdentity::generate().expect("identidad");
        let founded = SpaceState::found(&who, "Familia", "Ana", now()).expect("crear");
        serde_json::to_vec(&CreateSpaceRequest {
            genesis: founded.event,
        })
        .expect("json")
    };
    let create = |from: &'static str, body: Vec<u8>| {
        let relay = relay.clone();
        async move {
            relay
                .send("POST", "/v1/spaces", &[("x-forwarded-for", from)], body)
                .await
        }
    };
    // Cuentan también los intentos fallidos. Lo que el cliente escribe en la cabecera no le da
    // otro límite: vale el valor que añade el proxy.
    for attempt in 0..DEFAULT_SPACES_PER_IP_PER_DAY {
        let (body, expected) = if attempt % 2 == 0 {
            (genesis(), StatusCode::CREATED)
        } else {
            (b"{}".to_vec(), StatusCode::BAD_REQUEST)
        };
        assert_eq!(create("198.51.100.1", body).await.0, expected);
    }
    for from in ["198.51.100.1", "203.0.113.5, 198.51.100.1"] {
        fails(
            create(from, genesis()).await,
            StatusCode::TOO_MANY_REQUESTS,
            "space_create_rate_limited",
        );
    }
    assert_eq!(
        create("198.51.100.2", genesis()).await.0,
        StatusCode::CREATED
    );
    // Las demás rutas no gastan de este límite ni se ven afectadas por él.
    fails(
        relay
            .send(
                "GET",
                &format!("/v1/spaces/{}/changes", recipe_id()),
                &[("x-forwarded-for", "198.51.100.1")],
                Body::empty(),
            )
            .await,
        StatusCode::FORBIDDEN,
        "space_access_denied",
    );
}

#[tokio::test]
async fn the_invitation_page_says_nothing_about_the_space() {
    let web = TempDir::new("web");
    fs::create_dir_all(&web.0).expect("directorio");
    fs::write(
        web.0.join("index.html"),
        "<!doctype html><html><head><title>CocinameTu Web</title></head></html>",
    )
    .expect("index.html");
    for static_dir in [None, Some(web.0.clone())] {
        let has_web = static_dir.is_some();
        let state = RelayAppState::new_in_memory().with_static_dir(static_dir);
        let relay = Relay {
            storage: Arc::clone(&state.storage),
            app: build_relay_router(state),
        };
        let space = Space::new(&relay).await;
        let real = relay
            .send("GET", &format!("/b/{}", space.id), &[], Body::empty())
            .await;
        let missing = relay
            .send("GET", &format!("/b/{}", recipe_id()), &[], Body::empty())
            .await;
        let share = relay.send("GET", "/s/abc123", &[], Body::empty()).await;
        assert_eq!(real.0, StatusCode::OK);
        assert_eq!(real.1, missing.1);
        assert_eq!(real.2, missing.2);
        assert_eq!(real.1["referrer-policy"], share.1["referrer-policy"]);
        assert_eq!(real.1["cache-control"], share.1["cache-control"]);
        let html = String::from_utf8(real.2.to_vec()).expect("html");
        assert!(!html.contains(&space.id));
        assert!(html.contains("Te han invitado a un buzón de recetas"));
        assert_eq!(html.contains("CocinameTu Web"), has_web);
        assert_eq!(
            relay.send("GET", "/b/%E0%A4%A", &[], Body::empty()).await.0,
            StatusCode::BAD_REQUEST
        );
    }
}
