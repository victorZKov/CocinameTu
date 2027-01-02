use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use recetario_crypto::{
    decode_base64url, SharedRecipeBundle, SyncChannelKey, SyncDeltaPayloadV1, SyncSender,
};
use recetario_db::ImportConflict;
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    SourceType, StepItem,
};
use recetario_heuristic_nlp::WrittenRecipe;
use recetario_relay_server::{
    build_relay_router, CreateQrSessionRequest, ListSyncDeltasResponse, PostSyncDeltaResponse,
    QrPairedNotification, RelayAppState,
};
use recetario_tauri_app_lib::{
    ImportChoiceDto, ImportDecisionDto, LinkedBrowserDto, TauriBoundaryError, TauriCoreState,
    MAX_SYNC_PULL_BYTES,
};
use tauri_plugin_mobile_security::{DesktopSecurityEngine, MobileSecurityError};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;
use wasm_web::{
    active_sync_channel_token_core, begin_qr_web_session_core, complete_qr_web_session_core,
    destroy_web_session_core, open_active_sync_delta_core, seal_active_sync_delta_core,
    WasmQrSessionStarted,
};

static WASM_SESSION_GUARD: AsyncMutex<()> = AsyncMutex::const_new(());

fn sample_web_recipe(id: String, title: &str, extra_ingredient: &str) -> RecipeDocV1 {
    RecipeDocV1 {
        schema_version: 1,
        id,
        title: title.to_string(),
        author_note: Some("Creada desde el navegador vinculado".to_string()),
        servings_base: 4,
        prep_minutes: 10,
        cook_minutes: 20,
        difficulty: Difficulty::Easy,
        category: DishCategory::Main,
        flavors: FlavorProfile {
            sweet: 1,
            salty: 3,
            sour: 1,
            bitter: 0,
            umami: 3,
            spicy: 0,
        },
        ingredients: vec![
            IngredientItem {
                id: new_uuid_v7(),
                display_text: "400 g de tomate maduro".to_string(),
                canonical_food_id: Some("tomate".to_string()),
                quantity_value: Some(400.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(400.0),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
            IngredientItem {
                id: new_uuid_v7(),
                display_text: extra_ingredient.to_string(),
                canonical_food_id: None,
                quantity_value: None,
                quantity_unit: None,
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
        ],
        steps: vec![StepItem {
            step_number: 1,
            instruction: "Cocinar a fuego medio durante 20 minutos.".to_string(),
            timer_seconds: Some(1200),
            temperature_celsius: None,
        }],
    }
}

async fn pair_mobile_and_web_live(
    mobile: &TauriCoreState,
    base_url: &str,
    session_id: &str,
) -> LinkedBrowserDto {
    destroy_web_session_core();
    let http = reqwest::Client::new();
    let started: WasmQrSessionStarted =
        serde_json::from_str(&begin_qr_web_session_core(session_id).expect("sesión QR Wasm"))
            .expect("parsear WasmQrSessionStarted");

    let reg_resp = http
        .post(format!("{base_url}/v1/qr/session"))
        .json(&CreateQrSessionRequest {
            session_id: Some(started.session_id.clone()),
            xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
        })
        .send()
        .await
        .expect("POST /v1/qr/session");
    assert!(reg_resp.status().is_success());

    let sse_url = format!("{base_url}/v1/qr/session/{}/stream", started.session_id);
    let sse_client = http.clone();
    let sse_task = tokio::spawn(async move {
        sse_client
            .get(sse_url)
            .send()
            .await
            .expect("abrir SSE")
            .text()
            .await
            .expect("leer cuerpo SSE")
    });
    tokio::task::yield_now().await;

    mobile
        .confirm_web_pairing_with_device(&started.qr_uri, |_| Ok(()))
        .expect("confirmar vinculación");
    let linked = mobile
        .pair_web_qr_via_relay(base_url, &started.qr_uri, "Firefox Sobremesa")
        .await
        .expect("emparejar navegador QR vía relay");

    let sse_text = sse_task.await.expect("SSE recibido");
    let data_line = sse_text
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("data: "))
        .expect("data SSE");
    let notif: QrPairedNotification = serde_json::from_str(data_line).expect("JSON SSE");
    let handshake = decode_base64url(&notif.sealed_handshake_b64).expect("handshake b64");
    complete_qr_web_session_core(&handshake).expect("handshake Wasm completado");

    linked
}

/// Token de canal que el navegador vinculado envía en `X-Sync-Token`, derivado en Wasm de `K_sync`.
fn web_sync_token() -> String {
    active_sync_channel_token_core().expect("token de canal de la sesión web")
}

async fn push_web_delta(
    base_url: &str,
    channel_id: &str,
    seq: u64,
    recipes: Vec<RecipeDocV1>,
) -> PostSyncDeltaResponse {
    push_web_delta_with_deletions(base_url, channel_id, seq, recipes, Vec::new()).await
}

async fn push_web_delta_with_deletions(
    base_url: &str,
    channel_id: &str,
    seq: u64,
    recipes: Vec<RecipeDocV1>,
    deleted_recipe_ids: Vec<String>,
) -> PostSyncDeltaResponse {
    let payload = SyncDeltaPayloadV1 {
        sender: SyncSender::Web,
        sequence: seq,
        exported_at_unix: 1_735_700_000 + i64::try_from(seq).unwrap_or(0),
        upserted_recipes: recipes
            .into_iter()
            .map(|recipe| SharedRecipeBundle {
                recipe,
                cover_webp: None,
            })
            .collect(),
        deleted_recipe_ids,
    };
    let json = serde_json::to_string(&payload).expect("serializar delta");
    let opaque = seal_active_sync_delta_core(&json).expect("sellar delta en wasm");

    let resp = reqwest::Client::new()
        .post(format!("{base_url}/v1/sync/{channel_id}"))
        .header("content-type", "application/octet-stream")
        .header("x-sync-token", web_sync_token())
        .body(opaque)
        .send()
        .await
        .expect("POST /v1/sync");
    assert_eq!(resp.status(), reqwest::StatusCode::CREATED);
    resp.json::<PostSyncDeltaResponse>()
        .await
        .expect("parsear PostSyncDeltaResponse")
}

#[tokio::test]
async fn phase6_live_http_mobile_biometric_qr_pairing_and_revocation() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    destroy_web_session_core();

    // Levantar relay ciego en puerto efímero real
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let addr = listener.local_addr().expect("dirección local");
    let base_url = format!("http://{addr}");

    let relay_state = RelayAppState::new_in_memory();
    let app = build_relay_router(relay_state);
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let http = reqwest::Client::new();

    // 1. Navegador registra sesión QR X-Wing en el relay
    let started: WasmQrSessionStarted = serde_json::from_str(
        &begin_qr_web_session_core("qrs-live-mobile-01").expect("sesión QR Wasm"),
    )
    .expect("parsear WasmQrSessionStarted");

    let reg_resp = http
        .post(format!("{base_url}/v1/qr/session"))
        .json(&CreateQrSessionRequest {
            session_id: Some(started.session_id.clone()),
            xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
        })
        .send()
        .await
        .expect("POST /v1/qr/session");
    assert!(reg_resp.status().is_success());

    // Suscribirse al SSE antes de escanear con el móvil
    let sse_url = format!("{base_url}/v1/qr/session/{}/stream", started.session_id);
    let sse_client = http.clone();
    let sse_task = tokio::spawn(async move {
        sse_client
            .get(sse_url)
            .send()
            .await
            .expect("abrir SSE")
            .text()
            .await
            .expect("leer cuerpo SSE")
    });
    tokio::task::yield_now().await;

    // 2. Móvil Tauri verifica que sin confirmación biométrica se rechaza el emparejamiento
    let mobile = TauriCoreState::new_in_memory_seeded().expect("inicializar estado móvil Tauri");
    mobile
        .confirm_web_pairing_with_device(&started.qr_uri, |_| {
            Err(MobileSecurityError::BiometricRejected)
        })
        .expect_err("biometría rechazada");
    let denied = mobile
        .pair_web_qr_via_relay(&base_url, &started.qr_uri, "Firefox Sobremesa")
        .await;
    assert!(
        denied.is_err(),
        "sin FaceID/BiometricPrompt aprobado debe bloquearse antes de consumir la sesión"
    );

    // 3. Móvil aprueba biometría y completa `pair_web_qr_via_relay`
    mobile
        .confirm_web_pairing_with_device(&started.qr_uri, |_| Ok(()))
        .expect("confirmar vinculación");
    let linked = mobile
        .pair_web_qr_via_relay(&base_url, &started.qr_uri, "Firefox Sobremesa")
        .await
        .expect("emparejar navegador QR vía relay");
    assert!(!linked.revoked);
    assert_eq!(linked.last_synced_seq, 1);
    assert_eq!(mobile.list_linked_browsers().expect("listar").len(), 1);

    // 4. Navegador recibe notificación SSE, completa handshake X-Wing + ML-DSA-65 y descifra el recetario móvil
    let sse_text = sse_task.await.expect("SSE recibido");
    let data_line = sse_text
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("data: "))
        .expect("data SSE");
    let notif: QrPairedNotification = serde_json::from_str(data_line).expect("JSON SSE");

    let handshake = decode_base64url(&notif.sealed_handshake_b64).expect("handshake b64");
    complete_qr_web_session_core(&handshake).expect("handshake Wasm completado");

    let deltas: ListSyncDeltasResponse = http
        .get(format!(
            "{base_url}/v1/sync/{}?after_seq=0",
            linked.channel_id
        ))
        .header("x-sync-token", web_sync_token())
        .send()
        .await
        .expect("GET sync")
        .json()
        .await
        .expect("JSON deltas");
    assert_eq!(deltas.deltas.len(), 1);

    let raw_delta = decode_base64url(&deltas.deltas[0].blob_b64).expect("blob delta");
    let decrypted_json = open_active_sync_delta_core(&raw_delta).expect("descifrar recetario");
    assert!(decrypted_json.contains("Lentejas Estofadas"));

    // 5. Móvil revoca el navegador vinculado desde Ajustes -> canal responde 410 Gone
    let revoked_dto = mobile
        .revoke_linked_browser_via_relay(&linked.channel_id)
        .await
        .expect("revocar navegador");
    assert!(revoked_dto.revoked);

    let gone_resp = http
        .get(format!("{base_url}/v1/sync/{}", linked.channel_id))
        .header("x-sync-token", web_sync_token())
        .send()
        .await
        .expect("GET tras revocar");
    assert_eq!(gone_resp.status(), reqwest::StatusCode::GONE);

    destroy_web_session_core();
    server_handle.abort();
}

#[tokio::test]
async fn web_created_recipe_reaches_mobile_database() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = std::env::temp_dir().join(format!("cry22-web-to-mobile-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");
    let mobile = TauriCoreState::open_at_path(db_path.clone(), None).expect("open mobile db");
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-cry22-new-01").await;

    let web_recipe = sample_web_recipe(
        new_uuid_v7(),
        "Salmorejo cordobés desde la web",
        "100 g de pan de telera",
    );
    push_web_delta(&base_url, &linked.channel_id, 2, vec![web_recipe.clone()]).await;

    // Simular reinicio del móvil para verificar que las claves del canal sobreviven en SQLite.
    drop(mobile);
    let reopened = TauriCoreState::open_at_path(db_path.clone(), None).expect("reopen mobile db");
    let pull = reopened
        .pull_linked_browsers_sync()
        .await
        .expect("pull deltas");
    assert_eq!(pull.saved_new, 1);
    assert_eq!(pull.conflicts_count, 0);

    let db = recetario_db::Database::open(&db_path).expect("open raw sqlite");
    let active = db.list_active_recipes().expect("list_active_recipes");
    assert!(
        active
            .iter()
            .any(|r| r.doc.id == web_recipe.id && r.doc.title == web_recipe.title),
        "la receta creada en la web debe aparecer en list_active_recipes() del móvil"
    );

    destroy_web_session_core();
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn identical_recipe_from_web_is_not_duplicated() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile seeded");
    let existing = mobile.list_recipes().expect("list").remove(0).doc;
    let count_before = mobile.list_recipes().expect("count").len();

    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-cry22-ident-01").await;
    push_web_delta(&base_url, &linked.channel_id, 2, vec![existing]).await;

    let pull = mobile
        .pull_linked_browsers_sync()
        .await
        .expect("pull identical delta");
    assert_eq!(pull.saved_new, 0);
    assert_eq!(pull.already_present, 1);
    assert_eq!(pull.conflicts_count, 0);
    assert_eq!(
        mobile.list_recipes().expect("count after").len(),
        count_before
    );

    destroy_web_session_core();
    server_handle.abort();
}

#[tokio::test]
async fn conflicting_web_edit_requires_resolution() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile seeded");
    let local_card = mobile.list_recipes().expect("list").remove(0);
    let original_ingredients_len = local_card.doc.ingredients.len();
    let count_before = mobile.list_recipes().expect("count").len();

    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-cry22-conflict-01").await;

    let mut web_edited = local_card.doc.clone();
    web_edited.author_note = Some("Versión editada en el ordenador".to_string());
    web_edited.ingredients.push(IngredientItem {
        id: new_uuid_v7(),
        display_text: "1 hoja de laurel añadida en la web".to_string(),
        canonical_food_id: None,
        quantity_value: None,
        quantity_unit: None,
        normalized_grams: None,
        scaling_mode: ScalingMode::Linear,
        optional: false,
    });
    push_web_delta(&base_url, &linked.channel_id, 2, vec![web_edited]).await;

    let pull = mobile
        .pull_linked_browsers_sync()
        .await
        .expect("pull conflicting delta");
    assert_eq!(pull.saved_new, 0);
    assert_eq!(pull.conflicts_count, 1);
    assert_eq!(pull.import_previews.len(), 1);
    let preview = &pull.import_previews[0];
    assert_eq!(preview.recipes.len(), 1);
    assert!(matches!(
        preview.recipes[0].conflict,
        ImportConflict::Changed { .. }
    ));

    // Sin decisión del usuario, la receta local sigue intacta y no se ha añadido ninguna.
    let current = mobile
        .list_recipes()
        .expect("list after pull")
        .into_iter()
        .find(|r| r.doc.id == local_card.doc.id)
        .expect("local recipe preserved");
    assert_eq!(current.doc.ingredients.len(), original_ingredients_len);
    assert_eq!(current.doc.author_note, local_card.doc.author_note);
    assert_eq!(mobile.list_recipes().expect("count").len(), count_before);

    // Con decisión explícita del usuario sí se aplica (p. ej. guardar como variante familiar).
    let applied = mobile
        .apply_import(
            &preview.import_token,
            &[ImportDecisionDto {
                index: 0,
                choice: ImportChoiceDto::SaveAsFamilyVariant,
            }],
        )
        .expect("resolve conflict");
    assert_eq!(applied.saved_as_variant, 1);
    assert_eq!(
        mobile.list_recipes().expect("count after resolve").len(),
        count_before + 1
    );

    destroy_web_session_core();
    server_handle.abort();
}

fn skip_all(preview: &recetario_tauri_app_lib::ImportPreviewDto) -> Vec<ImportDecisionDto> {
    preview
        .recipes
        .iter()
        .map(|recipe| ImportDecisionDto {
            index: recipe.index,
            choice: ImportChoiceDto::Skip,
        })
        .collect()
}

#[tokio::test]
async fn undecided_sync_conflicts_are_offered_again_until_decided() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = std::env::temp_dir().join(format!("sync-conflicts-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");
    let open =
        || TauriCoreState::open_at_path(db_path.clone(), Some(dir.join("media"))).expect("abrir");
    let mobile = open();
    let mut local = Vec::new();
    for n in 0..6 {
        let doc = sample_web_recipe(new_uuid_v7(), &format!("Guiso número {n}"), "sal");
        local.push(doc);
    }
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-conflictos-343").await;
    push_web_delta(&base_url, &linked.channel_id, 2, local.clone()).await;
    let first = mobile.pull_linked_browsers_sync().await.expect("recibir");
    assert_eq!(first.saved_new, 6);

    let edited: Vec<RecipeDocV1> = local
        .iter()
        .map(|doc| {
            let mut doc = doc.clone();
            doc.author_note = Some("Cambiada en el ordenador".to_string());
            doc
        })
        .collect();
    push_web_delta(&base_url, &linked.channel_id, 3, edited).await;
    let pull = mobile
        .pull_linked_browsers_sync()
        .await
        .expect("conflictos");
    assert_eq!(pull.conflicts_count, 6);
    assert_eq!(pull.import_previews.len(), 1);

    // Cerrar sin decidir y volver a sincronizar: lo mismo, con los mismos identificadores.
    let again = mobile.pull_linked_browsers_sync().await.expect("otra vez");
    assert_eq!(again.conflicts_count, 6);
    assert_eq!(
        again.import_previews[0].import_token,
        pull.import_previews[0].import_token
    );

    // Cerrar y abrir la aplicación, sin servidor.
    server_handle.abort();
    let _ = server_handle.await;
    drop(mobile);
    let mobile = open();
    let offered = mobile.pending_sync_conflicts().expect("sin conexión");
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].recipes.len(), 6);

    // Decidir una no toca las demás.
    mobile
        .apply_import(
            &offered[0].import_token,
            &[ImportDecisionDto {
                index: 2,
                choice: ImportChoiceDto::UpdateExisting,
            }],
        )
        .expect("cambiar la mía");
    let rest = mobile.pending_sync_conflicts().expect("quedan");
    assert_eq!(rest[0].recipes.len(), 5);

    // Borrada en el móvil después de llegar el conflicto: se ofrece como nueva y se puede guardar.
    let deleted = rest[0].recipes[0].card.doc.id.clone();
    mobile.delete_recipe(&deleted).expect("borrar");
    let rest = mobile.pending_sync_conflicts().expect("borrada");
    assert!(matches!(rest[0].recipes[0].conflict, ImportConflict::New));
    let saved = mobile
        .apply_import(
            &rest[0].import_token,
            &[ImportDecisionDto {
                index: 0,
                choice: ImportChoiceDto::Save,
            }],
        )
        .expect("guardar la borrada");
    assert_eq!(saved.saved_new, 1);

    let rest = mobile.pending_sync_conflicts().expect("quedan cuatro");
    assert_eq!(rest[0].recipes.len(), 4);
    mobile
        .apply_import(&rest[0].import_token, &skip_all(&rest[0]))
        .expect("dejar las mías");
    assert!(mobile.pending_sync_conflicts().expect("nada").is_empty());
    drop(mobile);
    assert!(open().pending_sync_conflicts().expect("nada").is_empty());

    destroy_web_session_core();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn deleting_on_the_computer_keeps_the_recipe_on_the_phone() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, build_relay_router(RelayAppState::new_in_memory())).await;
    });
    let dir = std::env::temp_dir().join(format!("web-delete-{}", new_uuid_v7()));
    let mobile =
        TauriCoreState::open_at_path(dir.join("recetario.sqlite"), None).expect("open mobile db");
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-web-delete-01").await;
    let recipe = sample_web_recipe(new_uuid_v7(), "Croquetas", "1 litro de leche");
    mobile
        .save_recipe(recipe.clone(), SourceType::Manual)
        .expect("guardar");

    push_web_delta_with_deletions(
        &base_url,
        &linked.channel_id,
        1,
        Vec::new(),
        vec![recipe.id.clone()],
    )
    .await;
    mobile.pull_linked_browsers_sync().await.expect("descargar");

    assert!(mobile
        .list_recipes()
        .expect("listar")
        .iter()
        .any(|card| card.doc.id == recipe.id));

    destroy_web_session_core();
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn already_processed_deltas_are_not_requested_again() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let captured_sync_queries: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = Arc::clone(&captured_sync_queries);

    let spy_app = build_relay_router(RelayAppState::new_in_memory()).layer(middleware::from_fn(
        move |req: Request, next: Next| {
            let captured = Arc::clone(&captured_clone);
            async move {
                if req.method() == reqwest::Method::GET && req.uri().path().starts_with("/v1/sync/")
                {
                    if let Ok(mut guard) = captured.lock() {
                        guard.push(req.uri().to_string());
                    }
                }
                next.run(req).await
            }
        },
    ));

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, spy_app).await;
    });

    let dir = std::env::temp_dir().join(format!("cry22-after-seq-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");
    let mobile = TauriCoreState::open_at_path(db_path.clone(), None).expect("open db");
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-cry22-seq-01").await;

    let r2 = sample_web_recipe(new_uuid_v7(), "Caldo gallego web", "200 g de grelos");
    push_web_delta(&base_url, &linked.channel_id, 2, vec![r2.clone()]).await;

    // Primera ejecución: pide after_seq=1 (el snapshot inicial fue seq=1) y procesa seq=2.
    let first_pull = mobile
        .pull_linked_browsers_sync()
        .await
        .expect("first pull");
    assert_eq!(first_pull.saved_new, 1);

    // Reiniciar estado sobre la misma base SQLite para verificar que last_pulled_seq=2 persiste.
    drop(mobile);
    let reopened = TauriCoreState::open_at_path(db_path, None).expect("reopen db");

    // Segunda ejecución: debe pedir after_seq=2 y no repetir seq=2.
    let second_pull = reopened
        .pull_linked_browsers_sync()
        .await
        .expect("second pull");
    assert_eq!(second_pull.saved_new, 0);
    assert_eq!(second_pull.already_present, 0);

    // Tercera ejecución tras otro envío web: pide after_seq=2, aplica seq=3 y avanza a 3.
    let r3 = sample_web_recipe(new_uuid_v7(), "Marmitako web", "300 g de bonito");
    push_web_delta(&base_url, &linked.channel_id, 3, vec![r3]).await;
    let third_pull = reopened
        .pull_linked_browsers_sync()
        .await
        .expect("third pull");
    assert_eq!(third_pull.saved_new, 1);

    let fourth_pull = reopened
        .pull_linked_browsers_sync()
        .await
        .expect("fourth pull");
    assert_eq!(fourth_pull.saved_new, 0);

    let queries = captured_sync_queries.lock().expect("lock").clone();
    assert_eq!(
        queries,
        vec![
            format!("/v1/sync/{}?after_seq=1", linked.channel_id),
            format!("/v1/sync/{}?after_seq=2", linked.channel_id),
            format!("/v1/sync/{}?after_seq=2", linked.channel_id),
            format!("/v1/sync/{}?after_seq=3", linked.channel_id),
        ]
    );

    destroy_web_session_core();
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn sync_pull_respects_timeout_and_size_limit() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay_state = RelayAppState::new_in_memory();

    // 1. Relay que no responde a tiempo en GET /v1/sync/{channel_id}
    let slow_sync_router = Router::new().route(
        "/v1/sync/{channel_id}",
        get(|| async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            (StatusCode::OK, "{}")
        }),
    );
    let pairing_router = build_relay_router(relay_state.clone())
        .route("/slow/{channel_id}", get(|| async { StatusCode::OK }));
    let _ = pairing_router;

    // Montar servidor de emparejamiento real primero para obtener un canal válido en el móvil.
    let listener_pair = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let pair_url = format!("http://{}", listener_pair.local_addr().expect("addr"));
    let pair_handle = tokio::spawn(async move {
        let _ = axum::serve(listener_pair, build_relay_router(relay_state)).await;
    });

    // Servidor lento en otro puerto, usando `prepare_web_qr_approval` sobre ese base_url.
    let slow_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind slow");
    let slow_url = format!("http://{}", slow_listener.local_addr().expect("slow addr"));
    let slow_handle = tokio::spawn(async move {
        let _ = axum::serve(slow_listener, slow_sync_router).await;
    });

    // Servidor con cuerpo mayor que MAX_SYNC_PULL_BYTES.
    let oversized_router = Router::new().route(
        "/v1/sync/{channel_id}",
        get(|| async {
            let big = vec![b'a'; MAX_SYNC_PULL_BYTES + 4096];
            Response::builder()
                .status(StatusCode::OK)
                .body(Body::from(big))
                .expect("build oversized response")
        }),
    );
    let big_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind big");
    let big_url = format!("http://{}", big_listener.local_addr().expect("big addr"));
    let big_handle = tokio::spawn(async move {
        let _ = axum::serve(big_listener, oversized_router).await;
    });

    // Caso A: Timeout legible
    {
        destroy_web_session_core();
        let started: WasmQrSessionStarted = serde_json::from_str(
            &begin_qr_web_session_core("qrs-cry22-timeout-01").expect("session"),
        )
        .expect("parse");
        let pk = decode_base64url(&started.xwing_pubkey_b64).expect("pk");

        let mobile_slow = TauriCoreState::new_in_memory_seeded().expect("mobile");
        mobile_slow
            .confirm_web_pairing_with_device(&started.qr_uri, |_| Ok(()))
            .expect("confirmar vinculación");
        mobile_slow
            .prepare_web_qr_approval(&started.qr_uri, &pk, &slow_url, "Navegador lento")
            .expect("prepare");

        let err = mobile_slow
            .pull_linked_browsers_sync_with_limits(Duration::from_millis(120), MAX_SYNC_PULL_BYTES)
            .await
            .expect_err("slow relay must fail with timeout");
        match err {
            TauriBoundaryError::Sharing { code, message } => {
                assert_eq!(code, "sync_timeout");
                assert!(!message.trim().is_empty());
            }
            other => panic!("se esperaba Sharing(sync_timeout), recibido: {other:?}"),
        }
    }

    // Caso B: Respuesta mayor que el tope de tamaño MAX_SYNC_PULL_BYTES
    {
        destroy_web_session_core();
        let started: WasmQrSessionStarted = serde_json::from_str(
            &begin_qr_web_session_core("qrs-cry22-oversize-01").expect("session"),
        )
        .expect("parse");
        let pk = decode_base64url(&started.xwing_pubkey_b64).expect("pk");

        let mobile_big = TauriCoreState::new_in_memory_seeded().expect("mobile");
        mobile_big
            .confirm_web_pairing_with_device(&started.qr_uri, |_| Ok(()))
            .expect("confirmar vinculación");
        mobile_big
            .prepare_web_qr_approval(&started.qr_uri, &pk, &big_url, "Navegador gigante")
            .expect("prepare");

        let err = mobile_big
            .pull_linked_browsers_sync()
            .await
            .expect_err("oversized body must be rejected");
        match err {
            TauriBoundaryError::Sharing { code, message } => {
                assert_eq!(code, "too_large");
                assert!(!message.trim().is_empty());
            }
            other => panic!("se esperaba Sharing(too_large), recibido: {other:?}"),
        }
    }

    let _ = pair_url;
    destroy_web_session_core();
    pair_handle.abort();
    slow_handle.abort();
    big_handle.abort();
}

async fn fetch_decrypted_deltas(
    base_url: &str,
    channel_id: &str,
    after_seq: u64,
) -> Vec<(u64, SyncDeltaPayloadV1)> {
    let list: ListSyncDeltasResponse = reqwest::Client::new()
        .get(format!(
            "{base_url}/v1/sync/{channel_id}?after_seq={after_seq}"
        ))
        .header("x-sync-token", web_sync_token())
        .send()
        .await
        .expect("GET /v1/sync")
        .json()
        .await
        .expect("JSON ListSyncDeltasResponse");

    list.deltas
        .into_iter()
        .map(|wire| {
            let raw = decode_base64url(&wire.blob_b64).expect("decode delta b64");
            let json = open_active_sync_delta_core(&raw).expect("open sync delta in wasm");
            let payload: SyncDeltaPayloadV1 =
                serde_json::from_str(&json).expect("parse SyncDeltaPayloadV1");
            (wire.seq, payload)
        })
        .collect()
}

#[tokio::test]
async fn saving_a_recipe_publishes_a_delta_to_linked_browsers() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile seeded");
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-rust22-save-01").await;

    let new_recipe = sample_web_recipe(
        new_uuid_v7(),
        "Bacalao al pil pil desde el móvil",
        "4 lomos de bacalao desalado",
    );
    mobile
        .save_recipe(new_recipe.clone(), SourceType::Manual)
        .expect("save recipe locally");
    let pushed = mobile
        .push_pending_sync_deltas()
        .await
        .expect("push pending delta");
    assert_eq!(pushed.channels_pushed, 1);
    assert_eq!(pushed.upserted_recipes, 1);

    let deltas = fetch_decrypted_deltas(&base_url, &linked.channel_id, 1).await;
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].0, 2);
    assert_eq!(deltas[0].1.upserted_recipes.len(), 1);
    assert_eq!(deltas[0].1.upserted_recipes[0].recipe.id, new_recipe.id);
    assert_eq!(
        deltas[0].1.upserted_recipes[0].recipe.title,
        new_recipe.title
    );
    assert!(deltas[0].1.deleted_recipe_ids.is_empty());

    let dictated = mobile
        .save_dictated_recipe(&WrittenRecipe {
            title: "Flan dictado".to_string(),
            servings: 4,
            ingredients: "4 huevos".to_string(),
            steps: "Bates los huevos".to_string(),
            note: String::new(),
        })
        .expect("save dictated recipe");
    mobile.push_pending_sync_deltas().await.expect("push");
    let deltas = fetch_decrypted_deltas(&base_url, &linked.channel_id, 2).await;
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].1.upserted_recipes[0].recipe.id, dictated.doc.id);

    destroy_web_session_core();
    server_handle.abort();
}

#[tokio::test]
async fn delta_contains_only_changes_since_last_push() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay_state = RelayAppState::new_in_memory();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let addr = listener.local_addr().expect("addr");
    let base_url = format!("http://{addr}");

    let state_for_server_1 = relay_state.clone();
    let mut server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, build_relay_router(state_for_server_1)).await;
    });

    let dir = std::env::temp_dir().join(format!("rust22-delta-outbox-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");
    let mobile = TauriCoreState::open_at_path(db_path.clone(), None).expect("open mobile db");
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-rust22-diff-01").await;

    // 1. Primer guardado: solo contiene la receta A.
    let recipe_a = sample_web_recipe(new_uuid_v7(), "Fabada asturiana móvil", "400 g de fabes");
    mobile
        .save_recipe(recipe_a.clone(), SourceType::Manual)
        .expect("save A");
    mobile.push_pending_sync_deltas().await.expect("push A");

    let d1 = fetch_decrypted_deltas(&base_url, &linked.channel_id, 1).await;
    assert_eq!(d1.len(), 1);
    assert_eq!(d1[0].1.upserted_recipes.len(), 1);
    assert_eq!(d1[0].1.upserted_recipes[0].recipe.id, recipe_a.id);

    // 2. Segundo guardado: solo contiene la receta B, sin repetir la receta A.
    let recipe_b = sample_web_recipe(new_uuid_v7(), "Pulpo á feira móvil", "1 kg de pulpo cocido");
    mobile
        .save_recipe(recipe_b.clone(), SourceType::Manual)
        .expect("save B");
    mobile.push_pending_sync_deltas().await.expect("push B");

    let d2 = fetch_decrypted_deltas(&base_url, &linked.channel_id, d1[0].0).await;
    assert_eq!(d2.len(), 1);
    assert_eq!(d2[0].1.upserted_recipes.len(), 1);
    assert_eq!(d2[0].1.upserted_recipes[0].recipe.id, recipe_b.id);

    // 3. Edición de A y borrado de B: el delta lleva solo A editada y B en deleted_recipe_ids.
    let mut recipe_a_edited = recipe_a.clone();
    recipe_a_edited.title = "Fabada asturiana mejorada".to_string();
    mobile
        .update_recipe(recipe_a_edited.clone())
        .expect("update A");
    mobile.delete_recipe(&recipe_b.id).expect("delete B");
    mobile
        .push_pending_sync_deltas()
        .await
        .expect("push edit+delete");

    let d3 = fetch_decrypted_deltas(&base_url, &linked.channel_id, d2[0].0).await;
    assert_eq!(d3.len(), 1);
    assert_eq!(d3[0].1.upserted_recipes.len(), 1);
    assert_eq!(d3[0].1.upserted_recipes[0].recipe.id, recipe_a.id);
    assert_eq!(
        d3[0].1.upserted_recipes[0].recipe.title,
        "Fabada asturiana mejorada"
    );
    assert_eq!(d3[0].1.deleted_recipe_ids, vec![recipe_b.id.clone()]);

    // 4. Con el servidor parado: el guardado local termina bien y queda pendiente en SQLite.
    server_handle.abort();
    let _ = (&mut server_handle).await;

    let recipe_c = sample_web_recipe(
        new_uuid_v7(),
        "Arroz negro guardado sin red",
        "300 g de arroz bomba",
    );
    let saved_c = mobile
        .save_recipe(recipe_c.clone(), SourceType::Manual)
        .expect("offline local save must succeed");
    assert_eq!(saved_c.doc.title, "Arroz negro guardado sin red");

    let offline_push = mobile.push_pending_sync_deltas().await;
    assert!(
        offline_push.is_err(),
        "el push con el servidor parado debe fallar dejando la cola pendiente"
    );

    // Simular reinicio de la app y vuelta de la conexión: al abrir/sincronizar se publica C.
    drop(mobile);
    let reopened = TauriCoreState::open_at_path(db_path, None).expect("reopen db");

    let reconnected_listener = TcpListener::bind(addr).await.expect("rebind same port");
    let state_for_server_2 = relay_state.clone();
    let reconnected_handle = tokio::spawn(async move {
        let _ = axum::serve(reconnected_listener, build_relay_router(state_for_server_2)).await;
    });

    reopened
        .pull_linked_browsers_sync()
        .await
        .expect("sync al volver la conexión");

    let d4 = fetch_decrypted_deltas(&base_url, &linked.channel_id, d3[0].0).await;
    assert_eq!(d4.len(), 1);
    assert_eq!(d4[0].1.upserted_recipes.len(), 1);
    assert_eq!(d4[0].1.upserted_recipes[0].recipe.id, recipe_c.id);
    assert_eq!(
        d4[0].1.sequence,
        d3[0].1.sequence + 1,
        "un envío sin conexión no consume contador"
    );
    assert!(d4[0].1.deleted_recipe_ids.is_empty());

    destroy_web_session_core();
    reconnected_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sesión QR nueva del navegador simulado: devuelve la URI del código y la clave pública `X-Wing`.
fn fresh_web_qr_session(session_id: &str) -> (String, Vec<u8>) {
    destroy_web_session_core();
    let started: WasmQrSessionStarted =
        serde_json::from_str(&begin_qr_web_session_core(session_id).expect("sesión QR Wasm"))
            .expect("parsear WasmQrSessionStarted");
    let pk = decode_base64url(&started.xwing_pubkey_b64).expect("clave pública");
    (started.qr_uri, pk)
}

#[tokio::test]
async fn pairing_and_revocation_send_nothing_to_a_disallowed_origin() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;

    // Servidor local que cuenta todo lo que recibe. `http://0.0.0.0:<puerto>` llega a él, pero no es
    // un origen admitido: solo lo son `https://` y `http://` con 127.0.0.1, localhost o [::1].
    let hits = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let router = Router::new().fallback({
        let hits = Arc::clone(&hits);
        move || {
            let hits = Arc::clone(&hits);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                StatusCode::OK
            }
        }
    });
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let blocked_url = format!("http://0.0.0.0:{port}");

    let (qr_uri, pk) = fresh_web_qr_session("qrs-app02-origin-01");
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    mobile
        .confirm_web_pairing_with_device(&qr_uri, |_| Ok(()))
        .expect("confirmar vinculación");

    let err = mobile
        .pair_web_qr_via_relay(&blocked_url, &qr_uri, "Navegador")
        .await
        .expect_err("un origen no admitido debe rechazarse");
    match err {
        TauriBoundaryError::Sharing { code, message } => {
            assert_eq!(code, "invalid_server");
            assert!(!message.trim().is_empty());
        }
        other => panic!("se esperaba Sharing(invalid_server), recibido: {other:?}"),
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // Revocación de un navegador cuyo servidor guardado no es un origen admitido: se anula en el
    // dispositivo y el secreto de revocación no sale hacia ese servidor.
    mobile
        .confirm_web_pairing_with_device(&qr_uri, |_| Ok(()))
        .expect("confirmar vinculación");
    let (_, _, linked) = mobile
        .prepare_web_qr_approval(&qr_uri, &pk, &blocked_url, "Navegador")
        .expect("preparar aprobación");
    mobile
        .revoke_linked_browser_via_relay(&linked.channel_id)
        .await
        .expect("anular en el dispositivo");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "el servidor no admitido no debe recibir ninguna petición"
    );

    destroy_web_session_core();
    server.abort();
}

#[tokio::test]
async fn pairing_rejects_an_oversized_public_key_response() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;

    // Una clave pública X-Wing mide 1216 bytes; el servidor responde con 64 KiB.
    let router = Router::new().route(
        "/v1/qr/session/{session_id}/pubkey",
        get(|| async {
            Response::builder()
                .status(StatusCode::OK)
                .body(Body::from(vec![0_u8; 64 * 1024]))
                .expect("build oversized response")
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let (qr_uri, _) = fresh_web_qr_session("qrs-app02-oversize-01");
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    mobile
        .confirm_web_pairing_with_device(&qr_uri, |_| Ok(()))
        .expect("confirmar vinculación");

    let err = mobile
        .pair_web_qr_via_relay(&base_url, &qr_uri, "Navegador")
        .await
        .expect_err("una clave pública mayor que el tope debe rechazarse");
    match err {
        TauriBoundaryError::Sharing { code, .. } => assert_eq!(code, "too_large"),
        other => panic!("se esperaba Sharing(too_large), recibido: {other:?}"),
    }
    assert!(mobile
        .list_linked_browsers()
        .expect("navegadores vinculados")
        .is_empty());

    destroy_web_session_core();
    server.abort();
}

#[tokio::test]
async fn pairing_fails_when_the_relay_does_not_answer_in_time() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;

    // El servidor acepta la conexión y tarda 5 segundos en responder.
    let router = Router::new().route(
        "/v1/qr/session/{session_id}/pubkey",
        get(|| async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            StatusCode::OK
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let (qr_uri, _) = fresh_web_qr_session("qrs-app02-timeout-01");
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    mobile
        .confirm_web_pairing_with_device(&qr_uri, |_| Ok(()))
        .expect("confirmar vinculación");

    let started_at = std::time::Instant::now();
    let result = mobile
        .pair_web_qr_via_relay_with_timeout(
            &base_url,
            &qr_uri,
            "Navegador",
            Duration::from_millis(200),
        )
        .await;
    let elapsed = started_at.elapsed();
    assert!(
        result.is_err(),
        "un servidor que no responde debe dar error"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "el error debe llegar al vencer el tiempo máximo, no cuando responde el servidor: {elapsed:?}"
    );

    destroy_web_session_core();
    server.abort();
}

fn seal_web_delta(recipe: RecipeDocV1) -> Vec<u8> {
    let json = serde_json::json!({
        "exported_at_unix": 1_735_700_000,
        "upserted_recipes": [{ "recipe": recipe, "cover_webp": null }],
        "deleted_recipe_ids": [],
    });
    seal_active_sync_delta_core(&json.to_string()).expect("sellar delta en wasm")
}

/// Publica un blob tal cual, como puede hacer el servidor al repetirlo o cambiar el orden.
async fn post_blob(base_url: &str, channel_id: &str, blob: Vec<u8>) {
    let resp = reqwest::Client::new()
        .post(format!("{base_url}/v1/sync/{channel_id}"))
        .header("content-type", "application/octet-stream")
        .header("x-sync-token", web_sync_token())
        .body(blob)
        .send()
        .await
        .expect("POST /v1/sync");
    assert_eq!(resp.status(), reqwest::StatusCode::CREATED);
}

#[tokio::test]
async fn mobile_rejects_replayed_and_reordered_web_deltas_after_restart() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    destroy_web_session_core();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = std::env::temp_dir().join(format!("cry03-replay-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");
    let mobile = TauriCoreState::open_at_path(db_path.clone(), None).expect("open db");
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-cry03-replay").await;

    let first = seal_web_delta(sample_web_recipe(
        new_uuid_v7(),
        "Gazpacho",
        "1 kg de tomate",
    ));
    let second = seal_web_delta(sample_web_recipe(
        new_uuid_v7(),
        "Ajoblanco",
        "100 g de ajo",
    ));

    // El servidor entrega primero el segundo: se acepta y se informa del salto.
    post_blob(&base_url, &linked.channel_id, second.clone()).await;
    let pull = mobile.pull_linked_browsers_sync().await.expect("pull 2");
    assert_eq!((pull.saved_new, pull.skipped_deltas), (1, 1));

    drop(mobile);
    let reopened = TauriCoreState::open_at_path(db_path, None).expect("reopen db");

    // Después entrega el primero y repite el segundo: se descartan los dos sin error.
    post_blob(&base_url, &linked.channel_id, first).await;
    post_blob(&base_url, &linked.channel_id, second).await;
    let pull = reopened
        .pull_linked_browsers_sync()
        .await
        .expect("pull repetidos");
    assert_eq!(
        (pull.saved_new, pull.already_present, pull.skipped_deltas),
        (0, 0, 0)
    );

    destroy_web_session_core();
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mobile_ignores_its_own_deltas_and_keeps_its_counter_after_restart() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    destroy_web_session_core();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = std::env::temp_dir().join(format!("cry03-counter-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");
    let mobile = TauriCoreState::open_at_path(db_path.clone(), None).expect("open db");
    let linked = pair_mobile_and_web_live(&mobile, &base_url, "qrs-cry03-counter").await;

    mobile
        .save_recipe(
            sample_web_recipe(new_uuid_v7(), "Cocido", "200 g de garbanzos"),
            SourceType::Manual,
        )
        .expect("save 1");
    mobile.push_pending_sync_deltas().await.expect("push 1");
    let pull = mobile.pull_linked_browsers_sync().await.expect("pull");
    assert_eq!(
        (pull.saved_new, pull.already_present, pull.skipped_deltas),
        (0, 0, 0)
    );

    drop(mobile);
    let reopened = TauriCoreState::open_at_path(db_path, None).expect("reopen db");
    reopened
        .save_recipe(
            sample_web_recipe(new_uuid_v7(), "Potaje", "200 g de alubias"),
            SourceType::Manual,
        )
        .expect("save 2");
    reopened.push_pending_sync_deltas().await.expect("push 2");

    // El navegador abre el snapshot y los dos envíos en orden, sin saltos.
    let counters: Vec<u64> = fetch_decrypted_deltas(&base_url, &linked.channel_id, 0)
        .await
        .into_iter()
        .map(|(_, delta)| delta.sequence)
        .collect();
    assert_eq!(counters, vec![1, 2, 3]);

    destroy_web_session_core();
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Relay que solo cuenta las peticiones que le llegan.
async fn counting_relay() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&hits);
    let router = Router::new().fallback(move || {
        seen.fetch_add(1, Ordering::SeqCst);
        async { StatusCode::OK }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (base_url, hits, server)
}

#[tokio::test]
async fn qr_pairing_fails_when_biometric_is_rejected() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let (base_url, hits, server) = counting_relay().await;
    let (qr_uri, _) = fresh_web_qr_session("qrs-cry06-rejected-01");
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    let engine = DesktopSecurityEngine::new();
    engine.set_biometric_approval(false).expect("rechazar");

    let err = mobile
        .pair_web_qr_with_device_confirmation(&base_url, &qr_uri, "Navegador", move |prompt| {
            engine.confirm_biometric(prompt)
        })
        .await
        .expect_err("sin confirmación no se vincula");
    assert!(
        matches!(err, TauriBoundaryError::Sharing { ref code, .. } if code == "pairing_not_confirmed")
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "el relay no recibe nada, tampoco `approve`"
    );
    assert!(mobile.list_linked_browsers().expect("listar").is_empty());

    destroy_web_session_core();
    server.abort();
}

#[tokio::test]
async fn qr_pairing_requires_explicit_confirmation() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let (base_url, hits, server) = counting_relay().await;
    let (qr_uri, _) = fresh_web_qr_session("qrs-cry06-screen-01");
    let (other_uri, _) = fresh_web_qr_session("qrs-cry06-screen-02");
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");

    assert!(mobile
        .pair_web_qr_via_relay(&base_url, &qr_uri, "Navegador")
        .await
        .is_err());

    // El ticket de un código no vale para otro, y se gasta al primer uso.
    let ticket = mobile
        .request_web_pairing_screen_confirmation(&qr_uri)
        .expect("aviso");
    assert!(mobile
        .confirm_web_pairing_on_screen(&other_uri, &ticket)
        .is_err());
    assert!(mobile
        .confirm_web_pairing_on_screen(&qr_uri, &ticket)
        .is_err());

    // La confirmación de un código no vincula otro.
    let ticket = mobile
        .request_web_pairing_screen_confirmation(&qr_uri)
        .expect("aviso");
    mobile
        .confirm_web_pairing_on_screen(&qr_uri, &ticket)
        .expect("sí");
    assert!(mobile
        .pair_web_qr_via_relay(&base_url, &other_uri, "Navegador")
        .await
        .is_err());
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    destroy_web_session_core();
    server.abort();
}

#[tokio::test]
async fn qr_pairing_succeeds_after_biometric_confirmation() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    destroy_web_session_core();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let started: WasmQrSessionStarted = serde_json::from_str(
        &begin_qr_web_session_core("qrs-cry06-approved-01").expect("sesión QR"),
    )
    .expect("parsear sesión QR");
    let registered = reqwest::Client::new()
        .post(format!("{base_url}/v1/qr/session"))
        .json(&CreateQrSessionRequest {
            session_id: Some(started.session_id.clone()),
            xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
        })
        .send()
        .await
        .expect("POST /v1/qr/session");
    assert!(registered.status().is_success());

    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    let engine = DesktopSecurityEngine::new();
    let linked = mobile
        .pair_web_qr_with_device_confirmation(
            &base_url,
            &started.qr_uri,
            "Navegador",
            move |prompt| engine.confirm_biometric(prompt),
        )
        .await
        .expect("vincular tras confirmar");
    assert!(!linked.revoked);
    assert_eq!(mobile.list_linked_browsers().expect("listar").len(), 1);

    // No queda nada aprobado para la siguiente vez.
    assert!(mobile
        .pair_web_qr_via_relay(&base_url, &started.qr_uri, "Navegador")
        .await
        .is_err());

    destroy_web_session_core();
    server.abort();
}

/// Relay real que además anota la cabecera `X-Revoke-Secret` de cada `DELETE` que recibe.
async fn spawn_recording_relay() -> (
    String,
    Arc<Mutex<Vec<(String, String)>>>,
    tokio::task::JoinHandle<()>,
) {
    let deletes: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&deletes);
    let router = build_relay_router(RelayAppState::new_in_memory()).layer(middleware::from_fn(
        move |req: Request, next: Next| {
            let seen = Arc::clone(&seen);
            async move {
                if req.method() == axum::http::Method::DELETE {
                    let secret = req
                        .headers()
                        .get("x-revoke-secret")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    seen.lock()
                        .expect("registro de DELETE")
                        .push((req.uri().path().to_string(), secret));
                }
                next.run(req).await
            }
        },
    ));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (base_url, deletes, server)
}

/// Registra en el relay una sesión QR como haría el navegador y devuelve el contenido del QR.
async fn register_web_qr_session(base_url: &str, session_id: &str) -> String {
    destroy_web_session_core();
    let started: WasmQrSessionStarted =
        serde_json::from_str(&begin_qr_web_session_core(session_id).expect("sesión QR Wasm"))
            .expect("parsear WasmQrSessionStarted");
    let response = reqwest::Client::new()
        .post(format!("{base_url}/v1/qr/session"))
        .json(&CreateQrSessionRequest {
            session_id: Some(started.session_id.clone()),
            xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
        })
        .send()
        .await
        .expect("POST /v1/qr/session");
    assert!(response.status().is_success());
    started.qr_uri
}

/// Carpeta temporal con la base de datos de una app, que se borra al terminar la prueba.
struct TempAppDir(std::path::PathBuf);

impl TempAppDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("cocinametu-linked-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("crear carpeta temporal");
        Self(dir)
    }

    fn open_app(&self) -> TauriCoreState {
        TauriCoreState::open_at_path(self.0.join("recetario.sqlite"), None).expect("abrir app")
    }
}

impl Drop for TempAppDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn linked_browser_can_be_listed_and_revoked_after_reopening_the_app() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let (base_url, deletes, server) = spawn_recording_relay().await;
    let app_dir = TempAppDir::new();

    let linked = {
        let mobile = app_dir.open_app();
        let qr_uri = register_web_qr_session(&base_url, "qrs-app05-reopen-01").await;
        mobile
            .confirm_web_pairing_with_device(&qr_uri, |_| Ok(()))
            .expect("confirmar vinculación");
        mobile
            .pair_web_qr_via_relay(&base_url, &qr_uri, "Firefox Sobremesa")
            .await
            .expect("emparejar")
    };
    let stored = recetario_db::Database::open(app_dir.0.join("recetario.sqlite"))
        .expect("abrir base")
        .list_linked_browsers()
        .expect("navegadores guardados")
        .remove(0);
    let sync_token = SyncChannelKey::from_base64url(&stored.sync_key_b64)
        .expect("clave de canal")
        .channel_token_b64(&stored.channel_id);

    let reopened = app_dir.open_app();
    let listed = reopened.list_linked_browsers().expect("listar");
    assert_eq!(listed, vec![linked.clone()]);

    let revoked = reopened
        .revoke_linked_browser_via_relay(&linked.channel_id)
        .await
        .expect("revocar");
    assert!(revoked.revoked);

    assert_eq!(
        *deletes.lock().expect("registro de DELETE"),
        vec![(
            format!("/v1/sync/{}", linked.channel_id),
            stored.revoke_secret_b64
        )]
    );
    let gone = reqwest::Client::new()
        .get(format!("{base_url}/v1/sync/{}", linked.channel_id))
        .header("x-sync-token", sync_token.as_str())
        .send()
        .await
        .expect("GET tras revocar");
    assert_eq!(gone.status(), reqwest::StatusCode::GONE);

    destroy_web_session_core();
    server.abort();
}

/// Relay real al que se le puede hacer responder con un error a la anulación o a la aprobación.
struct FaultyRelay {
    base_url: String,
    /// Estado con el que se contesta a `DELETE` sin que llegue al relay; 0 lo deja pasar.
    delete_status: Arc<AtomicUsize>,
    /// Lo mismo para `POST .../approve`.
    approve_status: Arc<AtomicUsize>,
    /// Peticiones `GET` y `POST` recibidas en `/v1/sync/{channel_id}`.
    sync_hits: Arc<AtomicUsize>,
    server: tokio::task::JoinHandle<()>,
}

impl FaultyRelay {
    async fn spawn() -> Self {
        let delete_status = Arc::new(AtomicUsize::new(0));
        let approve_status = Arc::new(AtomicUsize::new(0));
        let sync_hits = Arc::new(AtomicUsize::new(0));
        let (delete, approve, hits) = (
            Arc::clone(&delete_status),
            Arc::clone(&approve_status),
            Arc::clone(&sync_hits),
        );
        let router = build_relay_router(RelayAppState::new_in_memory()).layer(middleware::from_fn(
            move |req: Request, next: Next| {
                let (delete, approve, hits) =
                    (Arc::clone(&delete), Arc::clone(&approve), Arc::clone(&hits));
                async move {
                    let is_delete = req.method() == axum::http::Method::DELETE;
                    let path = req.uri().path();
                    let forced = if is_delete {
                        delete.load(Ordering::SeqCst)
                    } else if path.ends_with("/approve") {
                        approve.load(Ordering::SeqCst)
                    } else {
                        0
                    };
                    if !is_delete && path.starts_with("/v1/sync/") {
                        hits.fetch_add(1, Ordering::SeqCst);
                    }
                    match u16::try_from(forced)
                        .ok()
                        .and_then(|code| StatusCode::from_u16(code).ok())
                    {
                        Some(status) => Response::builder()
                            .status(status)
                            .body(Body::empty())
                            .expect("respuesta forzada"),
                        None => next.run(req).await,
                    }
                }
            },
        ));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let base_url = format!("http://{}", listener.local_addr().expect("addr"));
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Self {
            base_url,
            delete_status,
            approve_status,
            sync_hits,
            server,
        }
    }

    /// Para el servidor y espera a que deje de aceptar conexiones.
    async fn stop(self) {
        self.server.abort();
        let _ = self.server.await;
    }

    async fn pair(&self, mobile: &TauriCoreState, session_id: &str) -> LinkedBrowserDto {
        // El navegador completa el emparejamiento: así hay token de canal para `channel_status`.
        pair_mobile_and_web_live(mobile, &self.base_url, session_id).await
    }

    async fn channel_status(&self, channel_id: &str) -> reqwest::StatusCode {
        reqwest::Client::new()
            .get(format!("{}/v1/sync/{channel_id}", self.base_url))
            .header("x-sync-token", web_sync_token())
            .send()
            .await
            .expect("GET /v1/sync")
            .status()
    }
}

fn only_linked_browser(mobile: &TauriCoreState) -> LinkedBrowserDto {
    let mut list = mobile.list_linked_browsers().expect("listar");
    assert_eq!(list.len(), 1);
    list.remove(0)
}

fn assert_sharing_code(err: TauriBoundaryError, expected: &str) {
    match err {
        TauriBoundaryError::Sharing { code, message } => {
            assert_eq!(code, expected);
            assert!(!message.trim().is_empty());
        }
        other => panic!("se esperaba Sharing({expected}), recibido: {other:?}"),
    }
}

#[tokio::test]
async fn revoke_is_not_marked_when_relay_is_unreachable() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay = FaultyRelay::spawn().await;
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    let linked = relay.pair(&mobile, "qrs-rust23-offline-01").await;
    relay.stop().await;

    let err = mobile
        .revoke_linked_browser_via_relay(&linked.channel_id)
        .await
        .expect_err("sin servidor no se puede anular");
    assert_sharing_code(err, "revoke_unreachable");
    let listed = only_linked_browser(&mobile);
    assert!(!listed.revoked);
    assert!(listed.revocation_pending);

    destroy_web_session_core();
}

#[tokio::test]
async fn revoke_is_not_marked_on_relay_error_status() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay = FaultyRelay::spawn().await;

    for status in [401, 500] {
        let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
        let linked = relay
            .pair(&mobile, &format!("qrs-rust23-status-{status}"))
            .await;
        relay.delete_status.store(status, Ordering::SeqCst);

        let err = mobile
            .revoke_linked_browser_via_relay(&linked.channel_id)
            .await
            .expect_err("un error del servidor no anula el vínculo");
        assert_sharing_code(err, "revoke_rejected");
        let listed = only_linked_browser(&mobile);
        assert!(!listed.revoked, "estado {status}");
        assert!(listed.revocation_pending, "estado {status}");

        // 404: el canal ya no existe, la anulación se da por hecha.
        relay.delete_status.store(404, Ordering::SeqCst);
        let revoked = mobile
            .revoke_linked_browser_via_relay(&linked.channel_id)
            .await
            .expect("anular un canal inexistente");
        assert!(revoked.revoked);
        assert!(!revoked.revocation_pending);
        relay.delete_status.store(0, Ordering::SeqCst);
    }

    destroy_web_session_core();
    relay.stop().await;
}

#[tokio::test]
async fn failed_pairing_leaves_no_linked_browser() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay = FaultyRelay::spawn().await;
    relay.approve_status.store(500, Ordering::SeqCst);
    let app_dir = TempAppDir::new();
    let mobile = app_dir.open_app();
    let qr_uri = register_web_qr_session(&relay.base_url, "qrs-rust23-approve-01").await;

    mobile
        .confirm_web_pairing_with_device(&qr_uri, |_| Ok(()))
        .expect("confirmar vinculación");
    mobile
        .pair_web_qr_via_relay(&relay.base_url, &qr_uri, "Firefox Sobremesa")
        .await
        .expect_err("el relay rechaza la aprobación");
    assert!(mobile.list_linked_browsers().expect("listar").is_empty());
    assert!(app_dir
        .open_app()
        .list_linked_browsers()
        .expect("listar")
        .is_empty());

    destroy_web_session_core();
    relay.stop().await;
}

#[tokio::test]
async fn revoked_channel_is_gone_and_the_browser_is_listed_as_revoked() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay = FaultyRelay::spawn().await;
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    let linked = relay.pair(&mobile, "qrs-rust23-gone-01").await;

    mobile
        .revoke_linked_browser_via_relay(&linked.channel_id)
        .await
        .expect("anular");
    let listed = only_linked_browser(&mobile);
    assert!(listed.revoked);
    assert!(!listed.revocation_pending);
    assert_eq!(
        relay.channel_status(&linked.channel_id).await,
        reqwest::StatusCode::GONE
    );

    destroy_web_session_core();
    relay.stop().await;
}

#[tokio::test]
async fn pending_revocation_stops_sync_and_is_completed_by_a_later_operation() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay = FaultyRelay::spawn().await;
    let mobile = TauriCoreState::new_in_memory_seeded().expect("mobile");
    let linked = relay.pair(&mobile, "qrs-rust23-retry-01").await;
    relay.delete_status.store(500, Ordering::SeqCst);
    mobile
        .revoke_linked_browser_via_relay(&linked.channel_id)
        .await
        .expect_err("anulación rechazada");

    mobile
        .save_recipe(
            sample_web_recipe(new_uuid_v7(), "Pisto tras anular", "1 calabacín"),
            SourceType::Manual,
        )
        .expect("guardar receta");
    let pushed = mobile.push_pending_sync_deltas().await.expect("publicar");
    assert_eq!(pushed.channels_pushed, 0);
    mobile.pull_linked_browsers_sync().await.expect("descargar");
    assert_eq!(
        relay.sync_hits.load(Ordering::SeqCst),
        0,
        "a un navegador pendiente de anular no se le publica ni se le descarga nada"
    );
    assert!(mobile
        .build_encrypted_delta_for_channel(&linked.channel_id)
        .is_err());
    assert!(only_linked_browser(&mobile).revocation_pending);

    relay.delete_status.store(0, Ordering::SeqCst);
    mobile.pull_linked_browsers_sync().await.expect("descargar");
    let listed = only_linked_browser(&mobile);
    assert!(listed.revoked);
    assert!(!listed.revocation_pending);
    assert_eq!(
        relay.channel_status(&linked.channel_id).await,
        reqwest::StatusCode::GONE
    );

    destroy_web_session_core();
    relay.stop().await;
}

#[tokio::test]
async fn pending_revocation_survives_reopening_the_app() {
    let _wasm_guard = WASM_SESSION_GUARD.lock().await;
    let relay = FaultyRelay::spawn().await;
    let app_dir = TempAppDir::new();
    let linked = {
        let mobile = app_dir.open_app();
        let linked = relay.pair(&mobile, "qrs-rust23-reopen-01").await;
        relay.delete_status.store(500, Ordering::SeqCst);
        mobile
            .revoke_linked_browser_via_relay(&linked.channel_id)
            .await
            .expect_err("anulación rechazada");
        linked
    };

    let reopened = app_dir.open_app();
    let listed = only_linked_browser(&reopened);
    assert!(!listed.revoked);
    assert!(listed.revocation_pending);

    // La app pide los cambios al abrirse (`AppShell.svelte`), y eso reintenta la anulación.
    relay.delete_status.store(0, Ordering::SeqCst);
    reopened
        .pull_linked_browsers_sync()
        .await
        .expect("descargar");
    assert!(only_linked_browser(&reopened).revoked);
    assert_eq!(
        relay.channel_status(&linked.channel_id).await,
        reqwest::StatusCode::GONE
    );

    destroy_web_session_core();
    relay.stop().await;
}
