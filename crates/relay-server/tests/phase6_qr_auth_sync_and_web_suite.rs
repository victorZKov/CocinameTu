use std::fs;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Mutex;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use recetario_crypto::{
    approve_qr_session_from_mobile, decode_base64url, encode_base64url, parse_qr_pairing_uri,
    seal_sync_delta, CryptoError, HybridSigningKeypair, MailboxKeypair, SharedRecipeBundle,
    SyncDeltaPayloadV1, SyncSender, XWING_PUBLIC_KEY_BYTES,
};
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    StepItem,
};
use recetario_relay_server::{
    build_relay_router, ApproveQrSessionRequest, ApproveQrSessionResponse, CreateQrSessionRequest,
    CreateQrSessionResponse, IpRateLimiter, ListSyncDeltasResponse, PostSyncDeltaResponse,
    QrPairedNotification, RelayAppState, DEFAULT_QR_SESSION_TTL_SECONDS,
};
use tower::ServiceExt;
use wasm_web::{
    active_sync_channel_token_core, begin_qr_web_session_core, complete_qr_web_session_core,
    destroy_web_session_core, open_active_sync_delta_core, open_device_vault_core,
    seal_active_sync_delta_core, seal_device_vault_core, WasmQrSessionPaired, WasmQrSessionStarted,
};

/// Serializa tests que usan los singletons estáticos `PENDING_QR_SESSION` / `ACTIVE_SYNC_SESSION` de `wasm-web`.
fn wasm_session_test_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn secret_grandma_recipe(title: &str) -> RecipeDocV1 {
    RecipeDocV1 {
        schema_version: 1,
        id: new_uuid_v7(),
        title: title.to_string(),
        author_note: Some("Truco secreto familiar: azafrán tostado en seco 8 segundos".to_string()),
        servings_base: 4,
        prep_minutes: 15,
        cook_minutes: 30,
        difficulty: Difficulty::Medium,
        category: DishCategory::Main,
        flavors: FlavorProfile {
            sweet: 1,
            salty: 3,
            sour: 1,
            bitter: 0,
            umami: 4,
            spicy: 0,
        },
        ingredients: vec![IngredientItem {
            id: new_uuid_v7(),
            display_text: "400 g de arroz bomba".to_string(),
            canonical_food_id: Some("arroz_redondo".to_string()),
            quantity_value: Some(400.0),
            quantity_unit: Some("g".to_string()),
            normalized_grams: Some(400.0),
            scaling_mode: ScalingMode::Linear,
            optional: false,
        }],
        steps: vec![StepItem {
            step_number: 1,
            instruction: "Nacarar el arroz en aceite de oliva virgen extra durante 2 minutos."
                .to_string(),
            timer_seconds: Some(120),
            temperature_celsius: None,
        }],
    }
}

#[tokio::test]
async fn phase6_e2e_qr_pairing_sse_opaque_sync_vault_and_revocation() {
    let _guard = wasm_session_test_lock().lock().await;
    destroy_web_session_core();

    let state = RelayAppState::new_in_memory();
    let app = build_relay_router(state);

    // 1. El navegador Web (`wasm-web`) inicia sesión QR efímera X-Wing y renderiza QR compacto
    let started_json =
        begin_qr_web_session_core("qrs-cocinametu-e2e01").expect("iniciar sesión QR");
    let started: WasmQrSessionStarted =
        serde_json::from_str(&started_json).expect("JSON de sesión QR");
    assert!(started
        .qr_uri
        .starts_with("cocinametu://pair?s=qrs-cocinametu-e2e01&h="));
    // Con el secreto de emparejamiento (`&c=`, 25 caracteres más) el QR sigue siendo de baja
    // densidad: versión 7, 45 módulos por lado más el borde de 2.
    assert!(started.qr_uri.contains("&c="));
    assert!(
        started.qr_uri.len() < 125,
        "el QR debe ser de muy baja densidad visual"
    );
    assert!(started.qr_view_box_size > 20);
    assert!(started.qr_view_box_size <= 49);
    assert!(started.qr_path_d.starts_with('M'));

    let create_req = CreateQrSessionRequest {
        session_id: Some(started.session_id.clone()),
        xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
    };
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/qr/session")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&create_req).expect("serializar request"),
                ))
                .expect("request"),
        )
        .await
        .expect("respuesta");
    assert_eq!(resp.status(), StatusCode::CREATED);
    let created: CreateQrSessionResponse = serde_json::from_slice(
        &to_bytes(resp.into_body(), 64 * 1024)
            .await
            .expect("leer body"),
    )
    .expect("parsear CreateQrSessionResponse");
    assert_eq!(created.ttl_seconds, DEFAULT_QR_SESSION_TTL_SECONDS);

    // 2. El navegador abre stream SSE `/v1/qr/session/{id}/stream` en paralelo a la aprobación móvil
    let sse_app = app.clone();
    let sse_session_id = started.session_id.clone();
    let sse_task = tokio::spawn(async move {
        let sse_resp = sse_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/v1/qr/session/{sse_session_id}/stream"))
                    .body(Body::empty())
                    .expect("request SSE"),
            )
            .await
            .expect("respuesta SSE");
        assert_eq!(sse_resp.status(), StatusCode::OK);
        let raw_sse = to_bytes(sse_resp.into_body(), 256 * 1024)
            .await
            .expect("leer SSE");
        String::from_utf8(raw_sse.to_vec()).expect("SSE utf8")
    });

    // Dar margen a que la suscripción SSE quede registrada antes de aprobar
    tokio::task::yield_now().await;

    // 3. El móvil escanea el QR, descarga `pk_web`, verifica `BLAKE3(pk_web) == h`,
    //    encapsula `K_sync` con `X-Wing` y firma con `Ed25519 + ML-DSA-65`
    let parsed_qr = parse_qr_pairing_uri(&started.qr_uri).expect("URI QR válida");
    let pk_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/qr/session/{}/pubkey", parsed_qr.session_id))
                .body(Body::empty())
                .expect("request pubkey"),
        )
        .await
        .expect("respuesta pubkey");
    assert_eq!(pk_resp.status(), StatusCode::OK);
    let fetched_pk = to_bytes(pk_resp.into_body(), 16 * 1024)
        .await
        .expect("bytes pubkey");
    assert_eq!(fetched_pk.len(), XWING_PUBLIC_KEY_BYTES);

    let mobile_identity = HybridSigningKeypair::generate().expect("identidad híbrida móvil");
    let channel_id = "ch-familia-pqc-2026";
    let mobile_approval = approve_qr_session_from_mobile(
        &parsed_qr,
        &fetched_pk,
        &mobile_identity,
        channel_id,
        "iPhone de la Abuela",
    )
    .expect("aprobación criptográfica X-Wing + ML-DSA-65");

    let secret_recipe = secret_grandma_recipe("Paella Valenciana Secreta de Leña");
    let initial_delta = SyncDeltaPayloadV1 {
        sender: SyncSender::Mobile,
        sequence: 1,
        exported_at_unix: 1_775_000_000,
        upserted_recipes: vec![SharedRecipeBundle {
            recipe: secret_recipe.clone(),
            cover_webp: None,
        }],
        deleted_recipe_ids: Vec::new(),
    };
    let initial_opaque_blob =
        seal_sync_delta(channel_id, &mobile_approval.sync_key, &initial_delta)
            .expect("cifrar snapshot inicial con XChaCha20-Poly1305");

    // Verificar que el blob opaco que transita por el relay NO expone texto plano de la receta
    let lossy_wire = String::from_utf8_lossy(&initial_opaque_blob);
    assert!(!lossy_wire.contains("Paella Valenciana"));
    assert!(!lossy_wire.contains("azafrán tostado"));

    let approve_req = ApproveQrSessionRequest {
        channel_id: channel_id.to_string(),
        revoke_token_hash_b64: mobile_approval.revoke_token_hash_b64.clone(),
        sync_token_hash_b64: mobile_approval.sync_token_hash_b64.clone(),
        sealed_handshake_b64: encode_base64url(&mobile_approval.sealed_handshake),
        initial_sync_blob_b64: Some(encode_base64url(&initial_opaque_blob)),
    };
    let app_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/v1/qr/session/{}/approve", parsed_qr.session_id))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&approve_req).expect("serializar approve"),
                ))
                .expect("request approve"),
        )
        .await
        .expect("respuesta approve");
    assert_eq!(app_resp.status(), StatusCode::OK);
    let app_body: ApproveQrSessionResponse = serde_json::from_slice(
        &to_bytes(app_resp.into_body(), 64 * 1024)
            .await
            .expect("body approve"),
    )
    .expect("JSON approve");
    assert_eq!(app_body.initial_seq, Some(1));

    // Confirmar que `pk_web` efímera fue purgada inmediatamente tras el one-time fetch/approve
    let replay_pk_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/qr/session/{}/pubkey", parsed_qr.session_id))
                .body(Body::empty())
                .expect("replay pubkey"),
        )
        .await
        .expect("respuesta replay");
    assert_eq!(replay_pk_resp.status(), StatusCode::GONE);

    // 4. El navegador recibe el evento SSE `event: paired` y completa el handshake en `wasm-web`
    let sse_output = sse_task.await.expect("tarea SSE completada");
    assert!(sse_output.contains("event: paired"));
    let data_line = sse_output
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("línea data en SSE");
    let notif: QrPairedNotification =
        serde_json::from_str(data_line).expect("notificación QrPairedNotification");
    assert_eq!(notif.channel_id, channel_id);

    let handshake_bytes =
        decode_base64url(&notif.sealed_handshake_b64).expect("decodificar handshake");
    let paired_json =
        complete_qr_web_session_core(&handshake_bytes).expect("verificar ML-DSA-65 y abrir X-Wing");
    let paired: WasmQrSessionPaired = serde_json::from_str(&paired_json).expect("JSON paired");
    assert_eq!(paired.channel_id, channel_id);
    assert_eq!(paired.device_label, "iPhone de la Abuela");

    // El navegador deriva de `K_sync` el mismo token de canal que el móvil registró con su hash.
    let web_sync_token = active_sync_channel_token_core().expect("token de canal en Wasm");
    assert_eq!(
        web_sync_token,
        mobile_approval
            .sync_key
            .channel_token_b64(channel_id)
            .as_str()
    );

    // 5. El navegador descarga el delta opaco desde `/v1/sync/{channel_id}` y lo descifra en RAM Wasm
    let sync_get_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/sync/{channel_id}?after_seq=0"))
                .header("x-sync-token", web_sync_token.as_str())
                .body(Body::empty())
                .expect("GET sync"),
        )
        .await
        .expect("respuesta GET sync");
    assert_eq!(sync_get_resp.status(), StatusCode::OK);
    let sync_list: ListSyncDeltasResponse = serde_json::from_slice(
        &to_bytes(sync_get_resp.into_body(), 512 * 1024)
            .await
            .expect("body sync"),
    )
    .expect("JSON sync");
    assert_eq!(sync_list.deltas.len(), 1);

    let wire_blob = decode_base64url(&sync_list.deltas[0].blob_b64).expect("blob base64url");
    let opened_delta_json =
        open_active_sync_delta_core(&wire_blob).expect("descifrar delta en Wasm");
    let opened_delta: SyncDeltaPayloadV1 =
        serde_json::from_str(&opened_delta_json).expect("parsear delta");
    assert_eq!(
        opened_delta.upserted_recipes[0].recipe.title,
        "Paella Valenciana Secreta de Leña"
    );

    // 6. El navegador publica una nueva receta cifrada hacia el canal y prueba persistencia OPFS + zeroize
    let web_recipe = secret_grandma_recipe("Torrijas Caramelizadas de Semana Santa");
    let web_delta = SyncDeltaPayloadV1 {
        sender: SyncSender::Web,
        sequence: 2,
        exported_at_unix: 1_775_000_120,
        upserted_recipes: vec![SharedRecipeBundle {
            recipe: web_recipe,
            cover_webp: None,
        }],
        deleted_recipe_ids: Vec::new(),
    };
    let web_cipher = seal_active_sync_delta_core(
        &serde_json::to_string(&web_delta).expect("serializar delta web"),
    )
    .expect("cifrar delta en Wasm");

    let post_delta_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/v1/sync/{channel_id}"))
                .header("content-type", "application/octet-stream")
                .header("x-sync-token", web_sync_token.as_str())
                .body(Body::from(web_cipher))
                .expect("POST sync"),
        )
        .await
        .expect("respuesta POST sync");
    assert_eq!(post_delta_resp.status(), StatusCode::CREATED);
    let posted: PostSyncDeltaResponse = serde_json::from_slice(
        &to_bytes(post_delta_resp.into_body(), 32 * 1024)
            .await
            .expect("body post sync"),
    )
    .expect("JSON PostSyncDeltaResponse");
    assert_eq!(posted.seq, 2);

    // Verificar sellado de bóveda OPFS/IndexedDB ("Recordar en este equipo") y borrado zeroize en RAM
    let vault_blob = seal_device_vault_core("tok-opfs-test-99", "[{\"title\":\"Paella\"}]", "[]")
        .expect("sellar OPFS");
    destroy_web_session_core();
    assert!(
        open_active_sync_delta_core(&wire_blob).is_err(),
        "tras destroy_web_session_core la clave K_sync en RAM debe haber sido destruida con zeroize"
    );
    let reopened_vault =
        open_device_vault_core("tok-opfs-test-99", &vault_blob).expect("reabrir OPFS");
    assert!(reopened_vault.contains("Paella"));
    assert!(!reopened_vault.contains(channel_id));
    assert!(
        open_active_sync_delta_core(&wire_blob).is_err(),
        "abrir la bóveda no debe restaurar la vinculación"
    );

    // 7. Revocación desde el móvil: secreto inválido -> 403 Forbidden; secreto legítimo -> 200 OK; accesos posteriores -> 410 Gone
    let bad_revoke = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/v1/sync/{channel_id}"))
                .header("x-revoke-secret", "secreto-falso-atacante")
                .body(Body::empty())
                .expect("DELETE inválido"),
        )
        .await
        .expect("respuesta DELETE inválido");
    assert_eq!(bad_revoke.status(), StatusCode::FORBIDDEN);

    let ok_revoke = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/v1/sync/{channel_id}"))
                .header(
                    "x-revoke-secret",
                    mobile_approval.revoke_secret_b64.as_str(),
                )
                .body(Body::empty())
                .expect("DELETE válido"),
        )
        .await
        .expect("respuesta DELETE válido");
    assert_eq!(ok_revoke.status(), StatusCode::OK);

    let after_revoke_get = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/sync/{channel_id}"))
                .header("x-sync-token", web_sync_token.as_str())
                .body(Body::empty())
                .expect("GET tras revocación"),
        )
        .await
        .expect("respuesta GET tras revocación");
    assert_eq!(after_revoke_get.status(), StatusCode::GONE);
}

#[tokio::test]
async fn phase6_qr_mitm_blake3_mismatch_aborts_immediately() {
    let _guard = wasm_session_test_lock().lock().await;
    destroy_web_session_core();

    let state = RelayAppState::new_in_memory();
    let app = build_relay_router(state.clone());

    let started_json = begin_qr_web_session_core("qrs-mitm-attack-test").expect("sesión QR");
    let started: WasmQrSessionStarted = serde_json::from_str(&started_json).expect("JSON QR");

    let create_req = CreateQrSessionRequest {
        session_id: Some(started.session_id.clone()),
        xwing_pubkey_b64: started.xwing_pubkey_b64,
    };
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/qr/session")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&create_req).expect("serializar"),
                ))
                .expect("request"),
        )
        .await
        .expect("respuesta");
    assert_eq!(resp.status(), StatusCode::CREATED);

    // Simular un relay comprometido (MITM) que reemplaza `pk_web` por su propia clave X-Wing
    let attacker_xwing = MailboxKeypair::generate().expect("clave atacante");
    state
        .qr_hub
        .force_replace_qr_pubkey_for_test(
            &started.session_id,
            attacker_xwing.public_key_bytes().to_vec(),
        )
        .expect("reemplazar clave en hub");

    let pk_resp = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/qr/session/{}/pubkey", started.session_id))
                .body(Body::empty())
                .expect("GET pubkey"),
        )
        .await
        .expect("respuesta pubkey");
    let tampered_pk = to_bytes(pk_resp.into_body(), 16 * 1024)
        .await
        .expect("bytes pubkey");

    let parsed_qr = parse_qr_pairing_uri(&started.qr_uri).expect("parsear URI QR");
    let mobile_identity = HybridSigningKeypair::generate().expect("identidad móvil");

    let result = approve_qr_session_from_mobile(
        &parsed_qr,
        &tampered_pk,
        &mobile_identity,
        "ch-nunca-creado",
        "Móvil Familiar",
    );
    assert!(
        matches!(result, Err(CryptoError::QrPublicKeyMitmDetected)),
        "debe abortar con QrPublicKeyMitmDetected antes de encapsular K_sync"
    );
    destroy_web_session_core();
}

/// El secreto `c` del QR solo se muestra en pantalla: ni el alta de la sesión ni la aprobación lo
/// llevan, así que el relay no puede fabricar una aprobación que el navegador acepte.
#[tokio::test]
async fn relay_never_receives_qr_secret() {
    let _guard = wasm_session_test_lock().lock().await;
    destroy_web_session_core();

    let started_json =
        begin_qr_web_session_core("qrs-secreto-fuera-relay").expect("iniciar sesión QR");
    let started: WasmQrSessionStarted =
        serde_json::from_str(&started_json).expect("JSON de sesión QR");
    let parsed_qr = parse_qr_pairing_uri(&started.qr_uri).expect("URI QR válida");
    let secret_b64 = parsed_qr.pairing_secret.to_base64url();
    let secret_raw = decode_base64url(&secret_b64).expect("secreto en Base64URL");
    assert!(started.qr_uri.ends_with(&format!("&c={secret_b64}")));

    // Los campos que el navegador envía al relay no contienen el secreto.
    for sent_to_relay in [
        &started.session_id,
        &started.xwing_pubkey_b64,
        &started.pk_hash_b64,
    ] {
        assert!(!sent_to_relay.contains(&secret_b64));
    }
    let create_body = serde_json::to_string(&CreateQrSessionRequest {
        session_id: Some(started.session_id.clone()),
        xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
    })
    .expect("cuerpo de POST /v1/qr/session");
    assert!(!create_body.contains(&secret_b64));

    // El cuerpo de la aprobación que envía el móvil tampoco.
    let fetched_pk = decode_base64url(&started.xwing_pubkey_b64).expect("pk_web");
    let mobile_identity = HybridSigningKeypair::generate().expect("identidad móvil");
    let approval = approve_qr_session_from_mobile(
        &parsed_qr,
        &fetched_pk,
        &mobile_identity,
        "ch-secreto-fuera-relay",
        "Móvil Familiar",
    )
    .expect("aprobación");
    let approve_body = serde_json::to_string(&ApproveQrSessionRequest {
        channel_id: approval.channel_id.clone(),
        revoke_token_hash_b64: approval.revoke_token_hash_b64.clone(),
        sync_token_hash_b64: approval.sync_token_hash_b64.clone(),
        sealed_handshake_b64: encode_base64url(&approval.sealed_handshake),
        initial_sync_blob_b64: None,
    })
    .expect("cuerpo de POST /v1/qr/session/{id}/approve");
    assert!(!approve_body.contains(&secret_b64));
    assert!(!approval
        .sealed_handshake
        .windows(secret_raw.len())
        .any(|window| window == secret_raw.as_slice()));

    // Con lo que sí recibe (`session_id` y `pk_web`), el relay no consigue una aprobación válida:
    // tiene que inventarse el secreto.
    let forged_uri = started.qr_uri.replace(
        &format!("&c={secret_b64}"),
        &format!("&c={}", encode_base64url(&[0x5a_u8; 16])),
    );
    let forged_qr = parse_qr_pairing_uri(&forged_uri).expect("URI fabricada por el relay");
    let forged = approve_qr_session_from_mobile(
        &forged_qr,
        &fetched_pk,
        &HybridSigningKeypair::generate().expect("identidad del relay"),
        "ch-del-relay",
        "Móvil Familiar",
    )
    .expect("sobre fabricado");
    assert!(complete_qr_web_session_core(&forged.sealed_handshake).is_err());
    destroy_web_session_core();
}

#[tokio::test]
async fn phase6_static_spa_routes_and_strict_security_headers() {
    let tmp_dir = std::env::temp_dir().join(format!("cocinametu_static_test_{}", new_uuid_v7()));
    let assets_dir = tmp_dir.join("assets");
    fs::create_dir_all(&assets_dir).expect("crear temp dist");
    fs::write(
        tmp_dir.join("index.html"),
        "<!doctype html><html lang=\"es\"><title>cocinametu.es</title></html>",
    )
    .expect("escribir index.html");
    fs::write(assets_dir.join("wasm_web_bg.wasm"), b"\0asm\x01\0\0\0").expect("escribir wasm");

    let state = RelayAppState::new_in_memory().with_static_dir(Some(tmp_dir.clone()));
    let app = build_relay_router(state);

    for spa_route in ["/", "/app", "/s/0195f0a1", "/m/libro-abuela"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(spa_route)
                    .body(Body::empty())
                    .expect("GET ruta SPA"),
            )
            .await
            .expect("respuesta SPA");
        assert_eq!(resp.status(), StatusCode::OK, "falló ruta {spa_route}");

        let headers = resp.headers();
        assert!(headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(
                |csp| csp.contains("default-src 'self'") && csp.contains("'wasm-unsafe-eval'")
            ));
        assert_eq!(
            headers
                .get("cross-origin-opener-policy")
                .and_then(|v| v.to_str().ok()),
            Some("same-origin")
        );
        assert_eq!(
            headers
                .get("cross-origin-embedder-policy")
                .and_then(|v| v.to_str().ok()),
            Some("require-corp")
        );
        assert!(headers.get("strict-transport-security").is_some());
        assert_eq!(
            headers.get("x-frame-options").and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
    }

    // Verificar MIME `application/wasm` e inmutabilidad en `/assets/*.wasm`
    let wasm_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/assets/wasm_web_bg.wasm")
                .body(Body::empty())
                .expect("GET wasm"),
        )
        .await
        .expect("respuesta wasm");
    assert_eq!(wasm_resp.status(), StatusCode::OK);
    assert_eq!(
        wasm_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/wasm")
    );

    // Verificar `POST /v1/web/logout` con cabecera `Clear-Site-Data` (petición de la propia web)
    let logout_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/web/logout")
                .header("host", "cocinametu.es")
                .header("origin", "https://cocinametu.es")
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .expect("POST logout"),
        )
        .await
        .expect("respuesta logout");
    assert_eq!(logout_resp.status(), StatusCode::NO_CONTENT);
    assert!(logout_resp
        .headers()
        .get("clear-site-data")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("\"storage\"")));

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn relay_exits_with_error_when_static_dir_is_missing_or_empty() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_recetario-relay-server"))
        .env("RELAY_STATIC_DIR", "/ruta/que/no/existe")
        .output()
        .expect("ejecutar binario del relay");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("RELAY_STATIC_DIR no es una carpeta con index.html: /ruta/que/no/existe"),
        "mensaje de stderr inesperado:\n{stderr}"
    );
}

#[tokio::test]
async fn rate_limited_response_carries_security_headers() {
    let state = RelayAppState {
        rate_limiter: Arc::new(IpRateLimiter::new(1, Duration::from_secs(60))),
        max_blob_bytes: 128,
        // Las peticiones de esta prueba se distinguen por `X-Forwarded-For`, que solo cuenta
        // cuando el servidor declara un proxy de confianza delante.
        trusted_proxy_hops: 1,
        ..RelayAppState::new_in_memory()
    };
    let app = build_relay_router(state);

    let first = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/healthz")
                .header("x-forwarded-for", "198.51.100.1")
                .body(Body::empty())
                .expect("req 1"),
        )
        .await
        .expect("resp 1");
    assert_eq!(first.status(), StatusCode::OK);

    let second = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/healthz")
                .header("x-forwarded-for", "198.51.100.1")
                .body(Body::empty())
                .expect("req 2"),
        )
        .await
        .expect("resp 2");
    assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
    for hdr in [
        "content-security-policy",
        "strict-transport-security",
        "x-content-type-options",
        "x-frame-options",
    ] {
        assert!(
            second.headers().contains_key(hdr),
            "falta cabecera de seguridad `{hdr}` en 429"
        );
    }

    // 413 Payload Too Large desde otra IP también debe llevar las cabeceras de seguridad.
    let too_large = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/share")
                .header("x-forwarded-for", "198.51.100.2")
                .body(Body::from(vec![0x55_u8; 100_000]))
                .expect("req 413"),
        )
        .await
        .expect("resp 413");
    assert_eq!(too_large.status(), StatusCode::PAYLOAD_TOO_LARGE);
    for hdr in [
        "content-security-policy",
        "strict-transport-security",
        "x-content-type-options",
        "x-frame-options",
    ] {
        assert!(
            too_large.headers().contains_key(hdr),
            "falta cabecera de seguridad `{hdr}` en 413"
        );
    }

    // La ruta con capa propia (/v1/print/files/...) sigue llevando las cabeceras.
    let print_file_resp = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/print/files/order-1/interior.pdf")
                .header("x-forwarded-for", "198.51.100.3")
                .body(Body::empty())
                .expect("req print"),
        )
        .await
        .expect("resp print");
    assert_eq!(print_file_resp.status(), StatusCode::NOT_FOUND);
    assert!(print_file_resp
        .headers()
        .contains_key("content-security-policy"));
}
