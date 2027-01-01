use std::fs;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use recetario_crypto::{
    blake3_256, decode_base64url, encode_base64url, seal_recipe_bundle, Argon2BackupParams,
    CryptoError, HybridSigningKeypair, MailboxKeypair, SharedRecipeBundle, XWING_PUBLIC_KEY_BYTES,
};
use recetario_db::{Database, SaveRecipeInput};
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    StepItem,
};
use recetario_relay_server::{
    build_relay_router, HostedCheckoutPrintProvider, InMemoryBlindStorage, IpRateLimiter,
    ListMailboxItemsResponse, LocalEstimatorPrintProvider, PostMailboxItemResponse,
    PrintCheckoutRequest, PrintCheckoutResponse, PrintQuoteRequest, PrintQuoteResponse,
    RegisterMailboxRequest, RelayAppState, ShareUploadResponse, MAX_ENCRYPTED_BLOB_BYTES,
};
use recetario_sync_backup::{
    export_snapshot_atomic, restore_snapshot_file_atomic, BackupError, BackupProtection,
    WebDavBackupClient, WebDavConfig,
};
use tower::ServiceExt;
use wasm_web::{
    open_shared_recipe_core, scale_recipe_json_core, seal_recipe_for_mailbox_core,
    validate_recipe_json_core, verify_hybrid_signature_core, WasmWebError,
};

fn sample_family_recipe(title: &str) -> RecipeDocV1 {
    RecipeDocV1 {
        schema_version: 1,
        id: new_uuid_v7(),
        title: title.to_string(),
        author_note: Some("Receta manuscrita protegida con E2EE post-cuántico".to_string()),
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
        ingredients: vec![
            IngredientItem {
                id: new_uuid_v7(),
                display_text: "250 g de harina de trigo".to_string(),
                canonical_food_id: Some("harina_trigo".to_string()),
                quantity_value: Some(250.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(250.0),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
            IngredientItem {
                id: new_uuid_v7(),
                display_text: "16 g de levadura química".to_string(),
                canonical_food_id: Some("levadura_quimica".to_string()),
                quantity_value: Some(16.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(16.0),
                scaling_mode: ScalingMode::Leavening,
                optional: false,
            },
        ],
        steps: vec![StepItem {
            step_number: 1,
            instruction: "Hornear 35 minutos a 180 ºC.".to_string(),
            timer_seconds: Some(2100),
            temperature_celsius: Some(180),
        }],
    }
}

#[tokio::test]
async fn e2e_direct_share_blind_relay_opacity_and_wasm_reconstruction() {
    let app = build_relay_router(RelayAppState::new_in_memory());

    let doc = sample_family_recipe("Tarta de Santiago Secreta");
    let mut fake_webp = Vec::with_capacity(2048);
    for i in 0..2048_u32 {
        fake_webp.push(((i.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)) >> 24) as u8);
    }

    let bundle = SharedRecipeBundle {
        recipe: doc.clone(),
        cover_webp: Some(fake_webp.clone()),
    };

    // 1. El cliente comprime (zstd) y cifra (XChaCha20-Poly1305) manteniendo #key fuera de la petición HTTP
    let (opaque_blob, fragment_key_b64) = seal_recipe_bundle(&bundle).expect("seal bundle");

    let post_req = Request::builder()
        .method("POST")
        .uri("/v1/share?ttl_seconds=3600")
        .header("content-type", "application/octet-stream")
        .body(Body::from(opaque_blob.clone()))
        .expect("build post");

    let post_resp = app.clone().oneshot(post_req).await.expect("post share");
    assert_eq!(post_resp.status(), StatusCode::CREATED);
    let post_bytes = to_bytes(post_resp.into_body(), 1024 * 1024)
        .await
        .expect("body");
    let uploaded: ShareUploadResponse = serde_json::from_slice(&post_bytes).expect("json");

    // 2. El servidor devuelve únicamente bytes opacos sin saber nada de "Santiago" ni de JSON
    let get_req = Request::builder()
        .method("GET")
        .uri(format!("/v1/share/{}", uploaded.id))
        .body(Body::empty())
        .expect("build get");
    let get_resp = app.oneshot(get_req).await.expect("get share");
    assert_eq!(get_resp.status(), StatusCode::OK);
    let stored_on_server = to_bytes(get_resp.into_body(), 5 * 1024 * 1024)
        .await
        .expect("bytes");

    assert_eq!(stored_on_server.as_ref(), opaque_blob.as_slice());
    assert!(
        !stored_on_server
            .windows(8)
            .any(|w| w == b"Santiago" || w == b"harina_t"),
        "el servidor ciego jamás debe almacenar cadenas legibles de la receta"
    );

    // Sin el fragmento #key correcto, es imposible abrir el blob
    assert!(open_shared_recipe_core(&stored_on_server, "#clave_falsa_incorrecta").is_err());

    // 3. `wasm-web` reconstruye la receta y su foto intactas en el navegador usando `#key`
    let restored_json = open_shared_recipe_core(&stored_on_server, &format!("#{fragment_key_b64}"))
        .expect("wasm open share");
    let restored_bundle: SharedRecipeBundle =
        serde_json::from_str(&restored_json).expect("bundle json");
    assert_eq!(restored_bundle.recipe, doc);
    assert_eq!(restored_bundle.cover_webp, Some(fake_webp));
}

#[tokio::test]
async fn e2e_xwing_post_quantum_mailbox_via_wasm_and_mitm_server_substitution_abort() {
    let mem_storage = Arc::new(InMemoryBlindStorage::new());
    let state = RelayAppState {
        storage: mem_storage.clone(),
        print_provider: Arc::new(LocalEstimatorPrintProvider),
        rate_limiter: Arc::new(IpRateLimiter::new(100, Duration::from_secs(60))),
        max_blob_bytes: MAX_ENCRYPTED_BLOB_BYTES,
        ..RelayAppState::new_in_memory()
    };
    let app = build_relay_router(state);

    // 1. El creador del Libro Colaborativo genera par X-Wing (1.216 B pubkey) y lo registra en el relay
    let owner_kp = MailboxKeypair::generate().expect("owner xwing");
    let box_id = "libro-navidad-abuela";
    let invite_link = owner_kp.build_invite_link("https://cocinametu.app", box_id);
    let pk_hash_fragment = invite_link
        .split_once('#')
        .map(|(_, frag)| frag)
        .expect("fragment in invite link");

    let reg_body = serde_json::to_vec(&RegisterMailboxRequest {
        box_id: box_id.to_string(),
        xwing_pubkey_b64: encode_base64url(owner_kp.public_key_bytes()),
        owner_token_hash_b64: Some(encode_base64url(&blake3_256(&[3_u8; 32]))),
    })
    .expect("reg json");

    let reg_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/mailbox")
                .header("content-type", "application/json")
                .body(Body::from(reg_body))
                .expect("req"),
        )
        .await
        .expect("register");
    assert_eq!(reg_resp.status(), StatusCode::CREATED);

    // 2. Un familiar abre el enlace en la PWA (`wasm-web`), descarga la pubkey y envía su receta
    let pk_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/mailbox/{box_id}/pubkey"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("get pubkey");
    assert_eq!(pk_resp.status(), StatusCode::OK);
    let fetched_pk = to_bytes(pk_resp.into_body(), 4096).await.expect("pk bytes");
    assert_eq!(fetched_pk.len(), XWING_PUBLIC_KEY_BYTES);

    let cousin_recipe = sample_family_recipe("Polvorones caseros del primo Luis");
    let cousin_json = serde_json::to_string(&cousin_recipe).expect("json");

    // Validar y escalar desde wasm-web antes de enviar
    assert!(validate_recipe_json_core(&cousin_json).is_ok());
    let scaled_json = scale_recipe_json_core(&cousin_json, 8).expect("wasm scale");
    assert!(scaled_json.contains("500.0"));

    let sealed_envelope =
        seal_recipe_for_mailbox_core(&fetched_pk, pk_hash_fragment, box_id, &cousin_json)
            .expect("wasm x-wing seal");

    let post_item_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/v1/mailbox/{box_id}/items"))
                .body(Body::from(sealed_envelope))
                .expect("req"),
        )
        .await
        .expect("post item");
    assert_eq!(post_item_resp.status(), StatusCode::CREATED);
    let post_item_meta: PostMailboxItemResponse = serde_json::from_slice(
        &to_bytes(post_item_resp.into_body(), 4096)
            .await
            .expect("bytes"),
    )
    .expect("json");
    assert!(!post_item_meta.item_id.is_empty());

    // 3. El propietario descarga los sobres opacos y descifra en local con su clave privada X-Wing
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/mailbox/{box_id}/items"))
                .header("x-delete-secret", encode_base64url(&[3_u8; 32]))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("list items");
    assert_eq!(list_resp.status(), StatusCode::OK);
    let listed: ListMailboxItemsResponse = serde_json::from_slice(
        &to_bytes(list_resp.into_body(), 1024 * 1024)
            .await
            .expect("bytes"),
    )
    .expect("json");
    assert_eq!(listed.items.len(), 1);

    // El listado trae solo metadatos; el sobre se descarga por su identificador.
    let item_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/v1/mailbox/{box_id}/items/{}",
                    listed.items[0].item_id
                ))
                .header("x-delete-secret", encode_base64url(&[3_u8; 32]))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("get item");
    assert_eq!(item_resp.status(), StatusCode::OK);
    let raw_env = to_bytes(item_resp.into_body(), 1024 * 1024)
        .await
        .expect("bytes")
        .to_vec();
    let decrypted_bytes = owner_kp
        .open_item(box_id, &raw_env)
        .expect("xwing decapsulate");
    let decrypted_doc: RecipeDocV1 = serde_json::from_slice(&decrypted_bytes).expect("recipe json");
    assert_eq!(decrypted_doc, cousin_recipe);

    // 4. TEST NEGATIVO ANTI-MITM: el servidor comprometido sustituye la clave pública X-Wing por otra
    let attacker_kp = MailboxKeypair::generate().expect("attacker xwing");
    mem_storage
        .force_replace_mailbox_pubkey_for_test(box_id, attacker_kp.public_key_bytes().to_vec())
        .expect("tamper server pubkey");

    let tampered_pk_resp = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/v1/mailbox/{box_id}/pubkey"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("get tampered pk");
    let tampered_pk = to_bytes(tampered_pk_resp.into_body(), 4096)
        .await
        .expect("bytes");

    let mitm_result =
        seal_recipe_for_mailbox_core(&tampered_pk, pk_hash_fragment, box_id, &cousin_json);
    assert_eq!(
        mitm_result,
        Err(WasmWebError::Crypto(
            CryptoError::MailboxPublicKeyMitmDetected
        )),
        "el cliente Wasm DEBE abortar inmediatamente cuando el hash BLAKE3 de la pubkey no coincide con el #fragment"
    );
}

#[tokio::test]
async fn e2e_hybrid_pqt_signatures_in_wasm_rate_limiting_and_print_provider() {
    // 1. Firma híbrida Ed25519 + ML-DSA-65 verificada a través de wasm-web
    let kp = HybridSigningKeypair::generate().expect("keygen");
    let vk = kp.verifying_key();
    let msg = b"QrPairingPayload:v1:familia-zaragoza";
    let sig = kp.sign(msg);

    let vk_json = serde_json::to_string(&vk).expect("vk json");
    let sig_json = serde_json::to_string(&sig).expect("sig json");
    assert_eq!(
        verify_hybrid_signature_core(&vk_json, msg, &sig_json),
        Ok(true)
    );

    // Alterar la mitad clásica Ed25519 -> falso
    let mut bad_ed = sig.clone();
    let mut ed_raw = decode_base64url(&bad_ed.ed25519_sig_b64).expect("b64");
    ed_raw[5] ^= 0xFF;
    bad_ed.ed25519_sig_b64 = encode_base64url(&ed_raw);
    assert_eq!(
        verify_hybrid_signature_core(
            &vk_json,
            msg,
            &serde_json::to_string(&bad_ed).expect("json")
        ),
        Ok(false)
    );

    // Alterar la mitad post-cuántica ML-DSA-65 -> falso
    let mut bad_pq = sig;
    let mut pq_raw = decode_base64url(&bad_pq.mldsa65_sig_b64).expect("b64");
    pq_raw[500] ^= 0xFF;
    bad_pq.mldsa65_sig_b64 = encode_base64url(&pq_raw);
    assert_eq!(
        verify_hybrid_signature_core(
            &vk_json,
            msg,
            &serde_json::to_string(&bad_pq).expect("json")
        ),
        Ok(false)
    );

    // 2. Verificar PrintProvider (/v1/print/quote + /v1/print/checkout) y rate-limiting.
    // El pedido necesita una imprenta configurada: el estimador local solo calcula presupuestos.
    let strict_state = RelayAppState {
        storage: Arc::new(InMemoryBlindStorage::new()),
        print_provider: Arc::new(
            HostedCheckoutPrintProvider::new(
                "https://print.example.test/checkout",
                "https://relay.example.test/",
            )
            .expect("proveedor de checkout alojado"),
        ),
        rate_limiter: Arc::new(IpRateLimiter::new(3, Duration::from_secs(60))),
        max_blob_bytes: MAX_ENCRYPTED_BLOB_BYTES,
        ..RelayAppState::new_in_memory()
    };
    let app = build_relay_router(strict_state);

    let quote_req = PrintQuoteRequest {
        page_count: 120,
        trim_size: "170x240mm".to_string(),
        binding_type: "hardcover".to_string(),
        paper_ppi: 400,
        copies: 2,
        country_code: "ES".to_string(),
        postal_code: "28001".to_string(),
    };
    let q_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print/quote")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::from(serde_json::to_vec(&quote_req).expect("json")))
                .expect("req"),
        )
        .await
        .expect("quote");
    assert_eq!(q_resp.status(), StatusCode::OK);
    let quote: PrintQuoteResponse =
        serde_json::from_slice(&to_bytes(q_resp.into_body(), 4096).await.expect("bytes"))
            .expect("quote json");
    assert!(quote.total_cents > quote.printing_cents);

    let checkout_req = PrintCheckoutRequest {
        quote_id: quote.quote_id,
        page_count: 120,
        trim_size: "170x240mm".to_string(),
        binding_type: "hardcover".to_string(),
        copies: 2,
        country_code: "ES".to_string(),
        postal_code: "28001".to_string(),
        interior_pdf_sha256: "a".repeat(64),
        cover_pdf_sha256: "b".repeat(64),
    };
    let c_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print/checkout")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::from(serde_json::to_vec(&checkout_req).expect("json")))
                .expect("req"),
        )
        .await
        .expect("checkout");
    assert_eq!(c_resp.status(), StatusCode::CREATED);
    let checkout: PrintCheckoutResponse =
        serde_json::from_slice(&to_bytes(c_resp.into_body(), 4096).await.expect("bytes"))
            .expect("checkout json");
    assert_eq!(checkout.pdf_upload_ttl_seconds, 72 * 3600);

    // Petición #3 permitida, petición #4 desde la misma IP bloqueada con 429 Too Many Requests
    let r3 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/healthz")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("r3");
    assert_eq!(r3.status(), StatusCode::OK);

    let r4 = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/healthz")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("r4");
    assert_eq!(r4.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn e2e_encrypted_tar_zst_argon2id_snapshot_dedup_restore_and_webdav_roundtrip() {
    let temp_root = std::env::temp_dir().join(format!("cocinametu_p4_test_{}", new_uuid_v7()));
    let src_media = temp_root.join("src_media");
    let dst_dir = temp_root.join("restored");
    fs::create_dir_all(src_media.join("covers")).expect("mkdir");

    // Dos archivos de imagen con exactamente los mismos bytes -> deben deduplicarse a 1 único blob en el .tar.zst
    let duplicated_photo = b"RIFF_WEBP_SIMULATED_PHOTO_BYTES_FOR_DEDUPLICATION_TEST".repeat(32);
    let distinct_photo = b"SECOND_DISTINCT_FAMILY_RECIPE_MANUSCRIPT_PHOTO_BYTES".repeat(24);
    fs::write(src_media.join("covers/receta1.webp"), &duplicated_photo).expect("write 1");
    fs::write(
        src_media.join("covers/receta1_copia.webp"),
        &duplicated_photo,
    )
    .expect("write 2");
    fs::write(src_media.join("manuscrito.webp"), &distinct_photo).expect("write 3");

    let mut db = Database::open_in_memory().expect("db");
    let doc1 = sample_family_recipe("Arroz al horno de la abuela");
    let doc2 = sample_family_recipe("Rosquillas de anís");
    db.save_recipe(&SaveRecipeInput::from_doc(doc1.clone()))
        .expect("save 1");
    db.save_recipe(&SaveRecipeInput::from_doc(doc2.clone()))
        .expect("save 2");

    let backup_file = temp_root.join("familia_backup.tar.zst.enc");
    let protection = BackupProtection::EncryptedPassphrase {
        passphrase: "clave-maestra-familiar-2026".to_string().into(),
        params: Argon2BackupParams::interactive_fast(),
    };

    let manifest = export_snapshot_atomic(&db, Some(&src_media), &backup_file, &protection)
        .expect("export atomic encrypted backup");
    assert_eq!(manifest.active_recipes_count, 2);
    assert_eq!(manifest.media_files.len(), 3);
    assert_eq!(
        manifest.unique_media_blobs, 2,
        "3 archivos con 1 duplicado deben almacenarse como 2 blobs únicos"
    );

    // Sin contraseña o con contraseña errónea falla sin tocar el directorio de destino
    let restored_db_path = dst_dir.join("recetario_restaurado.sqlite");
    let restored_media_dir = dst_dir.join("media");
    assert!(matches!(
        restore_snapshot_file_atomic(&backup_file, &restored_db_path, &restored_media_dir, None),
        Err(BackupError::PassphraseRequired)
    ));
    assert!(restore_snapshot_file_atomic(
        &backup_file,
        &restored_db_path,
        &restored_media_dir,
        Some("clave-equivocada")
    )
    .is_err());
    assert!(!restored_db_path.exists());

    // Simular subida y descarga WebDAV contra un micro-endpoint Axum en localhost
    let webdav_state: Arc<std::sync::Mutex<Option<Vec<u8>>>> =
        Arc::new(std::sync::Mutex::new(None));
    let put_slot = Arc::clone(&webdav_state);
    let get_slot = Arc::clone(&webdav_state);
    let mock_dav = axum::Router::new().route(
        "/remote.php/dav/files/familia/backup.tar.zst.enc",
        axum::routing::put(move |body: Bytes| {
            let slot = Arc::clone(&put_slot);
            async move {
                *slot.lock().expect("lock") = Some(body.to_vec());
                StatusCode::CREATED
            }
        })
        .get(move || {
            let slot = Arc::clone(&get_slot);
            async move {
                match slot.lock().expect("lock").clone() {
                    Some(b) => (StatusCode::OK, b).into_response(),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock webdav");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_dav).await;
    });

    let dav_client = WebDavBackupClient::new(WebDavConfig {
        base_url: format!("http://{addr}/remote.php/dav/files/familia"),
        username: "familia".to_string(),
        password: "app-password".to_string().into(),
    })
    .expect("dav client");

    let raw_enc_bytes = fs::read(&backup_file).expect("read enc backup");
    dav_client
        .upload_backup("backup.tar.zst.enc", raw_enc_bytes.clone())
        .await
        .expect("webdav put");
    let downloaded_enc = dav_client
        .download_backup("backup.tar.zst.enc")
        .await
        .expect("webdav get");
    assert_eq!(downloaded_enc, raw_enc_bytes);

    let downloaded_path = temp_root.join("downloaded_from_nas.tar.zst.enc");
    fs::write(&downloaded_path, &downloaded_enc).expect("write downloaded");

    // Restaurar atómicamente y verificar SQLite + archivos deduplicados reconstruidos
    let report = restore_snapshot_file_atomic(
        &downloaded_path,
        &restored_db_path,
        &restored_media_dir,
        Some("clave-maestra-familiar-2026"),
    )
    .expect("restore ok");
    assert!(report.was_encrypted);
    assert_eq!(report.restored_media_files, 3);

    let restored_db = Database::open(&restored_db_path).expect("open restored sqlite");
    let recipes = restored_db.list_active_recipes().expect("list recipes");
    assert_eq!(recipes.len(), 2);
    assert_eq!(
        fs::read(restored_media_dir.join("covers/receta1.webp")).expect("r1"),
        duplicated_photo
    );
    assert_eq!(
        fs::read(restored_media_dir.join("covers/receta1_copia.webp")).expect("r2"),
        duplicated_photo
    );
    assert_eq!(
        fs::read(restored_media_dir.join("manuscrito.webp")).expect("r3"),
        distinct_photo
    );

    let _ = fs::remove_dir_all(&temp_root);
}
