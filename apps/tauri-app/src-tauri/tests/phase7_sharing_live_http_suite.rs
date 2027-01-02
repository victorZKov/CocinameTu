//! Fase 7 de extremo a extremo en la app nativa: dos dispositivos (`TauriCoreState`) comparten recetas a
//! través de un `relay-server` real en un puerto local, y también sin servidor (archivo `.cocina` y QR).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use base64::Engine as _;
use recetario_crypto::{
    blake3_256, cover_data_url_from_bytes, decode_base64url, encode_offline_recipe_qr,
    Argon2BackupParams,
};
use recetario_domain::new_uuid_v7;
use recetario_relay_server::{
    build_relay_router, RegisterMailboxRequest, RelayAppState, GENERIC_SHARE_OG_TITLE,
};
use recetario_tauri_app_lib::{
    ImportChoiceDto, ImportDecisionDto, ImportPreviewDto, ImportPreviewOutcomeDto, ImportSourceDto,
    RecipeCardDto, ShareRequestDto, TauriBoundaryError, TauriCoreState, MAX_MAILBOX_LIST_BYTES,
};
use tokio::net::TcpListener;

const CROQUETAS_V1: &str = "Croquetas de jamón de la tía Pili (6 personas)\nIngredientes:\n- 100 g de jamón serrano\n- 60 g de mantequilla\n- 70 g de harina de trigo\n- 600 ml de leche entera\nPreparación:\n1. Rehogar el jamón con la mantequilla 3 minutos.\n2. Añadir la harina y la leche y remover 15 minutos.";
const CROQUETAS_V2: &str = "Croquetas de jamón de la tía Pili (6 personas)\nIngredientes:\n- 150 g de jamón serrano\n- 60 g de mantequilla\n- 70 g de harina de trigo\n- 700 ml de leche entera\nPreparación:\n1. Rehogar el jamón con la mantequilla 3 minutos.\n2. Añadir la harina y la leche y remover 20 minutos.";
const CROQUETAS_V3: &str = "Croquetas de jamón de la tía Pili (6 personas)\nIngredientes:\n- 150 g de jamón serrano\n- 60 g de mantequilla\n- 70 g de harina de trigo\n- 700 ml de leche entera\n- 1 huevo\nPreparación:\n1. Rehogar el jamón con la mantequilla 3 minutos.\n2. Añadir la harina y la leche y remover 20 minutos.\n3. Enfriar 120 minutos antes de formar.";

fn fake_webp(len: usize) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
    bytes.resize(len.max(16), 0x5A);
    bytes
}

fn sharing_code(err: &TauriBoundaryError) -> &str {
    match err {
        TauriBoundaryError::Sharing { code, .. } => code,
        other => panic!("se esperaba un error de compartir, llegó: {other:?}"),
    }
}

fn ready(outcome: ImportPreviewOutcomeDto) -> ImportPreviewDto {
    match outcome {
        ImportPreviewOutcomeDto::Ready { preview } => preview,
        other => panic!("se esperaba una vista previa lista, llegó: {other:?}"),
    }
}

fn conflict_kinds(preview: &ImportPreviewDto) -> Vec<String> {
    preview
        .recipes
        .iter()
        .map(|entry| {
            serde_json::to_value(&entry.conflict).expect("conflicto serializable")["kind"]
                .as_str()
                .expect("kind")
                .to_string()
        })
        .collect()
}

fn all_with(preview: &ImportPreviewDto, choice: ImportChoiceDto) -> Vec<ImportDecisionDto> {
    preview
        .recipes
        .iter()
        .map(|entry| ImportDecisionDto {
            index: entry.index,
            choice,
        })
        .collect()
}

fn request(recipes: &[&RecipeCardDto], shared_by: &str) -> ShareRequestDto {
    ShareRequestDto {
        recipe_ids: recipes.iter().map(|card| card.doc.id.clone()).collect(),
        bundle_title: None,
        shared_by: Some(shared_by.to_string()),
        covers: HashMap::new(),
        public_preview: false,
    }
}

async fn spawn_relay() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("dirección local"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base_url, handle)
}

#[tokio::test]
async fn phase7_share_link_travels_through_the_relay_and_can_be_revoked() {
    let (base_url, server) = spawn_relay().await;
    let http = reqwest::Client::new();

    let sender = TauriCoreState::new_in_memory_seeded().expect("emisor");
    let receiver = TauriCoreState::new_in_memory_seeded().expect("receptor");
    sender
        .set_relay_base_url(&base_url)
        .expect("servidor local");

    let starters = sender.list_recipes().expect("recetas iniciales");
    let croquetas = sender
        .capture_from_ocr_text(CROQUETAS_V1)
        .expect("capturar croquetas");

    // 1. Envío de 3 recetas con nombre, remitente, una foto y título visible en la vista previa.
    let cover_url = cover_data_url_from_bytes(&fake_webp(4_000)).expect("portada");
    let mut pack = request(&[&starters[0], &starters[1], &croquetas], "Abuela Carmen");
    pack.bundle_title = Some("Recetas de Navidad".to_string());
    pack.public_preview = true;
    pack.covers
        .insert(croquetas.doc.id.clone(), cover_url.clone());

    let link = sender.create_share_link(pack).await.expect("crear enlace");
    assert!(link
        .share_url
        .starts_with(&format!("{base_url}/s/{}#", link.share_id)));
    assert_eq!(link.label, "Recetas de Navidad");
    assert_eq!(link.recipe_count, 3);
    assert_eq!(
        link.public_hint_title.as_deref(),
        Some("Recetas de Navidad")
    );
    assert!(link.can_revoke);
    assert!(link.expires_at_unix > link.created_at_unix);

    // El servidor solo conoce el título que el emisor decidió publicar; el contenido es opaco.
    let og_html = http
        .get(format!("{base_url}/s/{}", link.share_id))
        .send()
        .await
        .expect("GET /s/{id}")
        .text()
        .await
        .expect("html");
    assert!(og_html.contains("og:title"));
    assert!(og_html.contains("Recetas de Navidad"));
    let stored_blob = http
        .get(format!("{base_url}/v1/share/{}", link.share_id))
        .send()
        .await
        .expect("GET blob")
        .bytes()
        .await
        .expect("bytes");
    assert!(!stored_blob.windows(9).any(|w| w == b"Croquetas"));
    assert!(!stored_blob.windows(13).any(|w| w == b"Abuela Carmen"));

    // 2. Un enlace sin vista previa pública muestra el título genérico.
    let private_link = sender
        .create_share_link(request(&[&croquetas], "Abuela Carmen"))
        .await
        .expect("enlace sin título público");
    assert_eq!(private_link.public_hint_title, None);
    assert_eq!(private_link.label, croquetas.doc.title);
    let generic_html = http
        .get(format!("{base_url}/s/{}", private_link.share_id))
        .send()
        .await
        .expect("GET /s/{id}")
        .text()
        .await
        .expect("html");
    assert!(generic_html.contains(GENERIC_SHARE_OG_TITLE));
    assert!(!generic_html.contains("Croquetas"));

    // 3. Lista de enlaces activos, completa y filtrada por receta.
    assert_eq!(sender.list_share_links(None).expect("lista").len(), 2);
    assert_eq!(
        sender
            .list_share_links(Some(&starters[0].doc.id))
            .expect("lista filtrada")
            .iter()
            .map(|l| l.share_id.as_str())
            .collect::<Vec<_>>(),
        vec![link.share_id.as_str()]
    );
    assert!(sender
        .list_share_links(Some(&starters[2].doc.id))
        .expect("lista filtrada")
        .is_empty());

    // 4. El receptor abre el enlace: las dos recetas iniciales ya las tiene; las croquetas son nuevas.
    let preview = ready(
        receiver
            .preview_import(ImportSourceDto::Text {
                text: format!("  {}  ", link.share_url),
            })
            .await
            .expect("vista previa"),
    );
    assert_eq!(preview.bundle_title.as_deref(), Some("Recetas de Navidad"));
    assert_eq!(preview.shared_by.as_deref(), Some("Abuela Carmen"));
    assert_eq!(conflict_kinds(&preview), ["identical", "identical", "new"]);
    assert_eq!(
        preview.recipes[2].card.cover_data_url.as_deref(),
        Some(cover_url.as_str())
    );
    assert_eq!(receiver.list_recipes().expect("sin cambios").len(), 3);

    let result = receiver
        .apply_import(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::Save),
        )
        .expect("guardar");
    assert_eq!(
        (
            result.saved_new,
            result.already_present,
            result.saved_as_variant,
            result.updated,
            result.skipped
        ),
        (1, 2, 0, 0, 0)
    );
    assert_eq!(result.saved.len(), 1);
    assert_eq!(result.saved[0].doc.id, croquetas.doc.id);
    assert_eq!(result.saved[0].shared_by.as_deref(), Some("Abuela Carmen"));
    assert_eq!(
        result.saved[0].cover_data_url.as_deref(),
        Some(cover_url.as_str())
    );
    assert_eq!(receiver.list_recipes().expect("lista").len(), 4);

    // La importación pendiente se consume: no se puede aplicar dos veces.
    let replay = receiver
        .apply_import(&preview.import_token, &[])
        .expect_err("ya aplicada");
    assert_eq!(sharing_code(&replay), "import_expired");

    // 5. Anular el enlace: el servidor borra el paquete y el receptor ya no puede abrirlo.
    sender
        .revoke_share_link(&link.share_id)
        .await
        .expect("anular");
    let gone = http
        .get(format!("{base_url}/v1/share/{}", link.share_id))
        .send()
        .await
        .expect("GET tras anular");
    assert_eq!(gone.status().as_u16(), 404);
    let reopened = receiver
        .preview_import(ImportSourceDto::Text {
            text: link.share_url.clone(),
        })
        .await
        .expect_err("enlace anulado");
    assert_eq!(sharing_code(&reopened), "link_not_found");
    assert_eq!(
        sender
            .list_share_links(None)
            .expect("lista")
            .iter()
            .map(|l| l.share_id.as_str())
            .collect::<Vec<_>>(),
        vec![private_link.share_id.as_str()]
    );
    let twice = sender
        .revoke_share_link(&link.share_id)
        .await
        .expect_err("ya anulado");
    assert_eq!(sharing_code(&twice), "link_unknown");

    // 6. Texto que no es un enlace, y enlace con la clave cambiada.
    let not_a_link = receiver
        .preview_import(ImportSourceDto::Text {
            text: "hola, te paso la receta".to_string(),
        })
        .await
        .expect_err("no es un enlace");
    assert_eq!(sharing_code(&not_a_link), "invalid_link");
    let (without_key, _) = private_link.share_url.split_once('#').expect("fragmento");
    let wrong_key = receiver
        .preview_import(ImportSourceDto::Text {
            text: format!("{without_key}#{}", "A".repeat(43)),
        })
        .await
        .expect_err("clave incorrecta");
    assert_eq!(sharing_code(&wrong_key), "invalid_link_key");

    // 7. Sin servidor a la escucha, el error es el de conexión y no queda ningún enlace a medias.
    server.abort();
    let _ = server.await;
    let offline = sender
        .create_share_link(request(&[&croquetas], "Abuela Carmen"))
        .await
        .expect_err("sin servidor");
    assert_eq!(sharing_code(&offline), "offline");
    assert_eq!(sender.list_share_links(None).expect("lista").len(), 1);
}

#[tokio::test]
async fn phase7_import_conflicts_offer_variant_update_and_skip() {
    let (base_url, _server) = spawn_relay().await;

    let sender = TauriCoreState::new_in_memory_seeded().expect("emisor");
    let receiver = TauriCoreState::new_in_memory_seeded().expect("receptor");
    sender
        .set_relay_base_url(&base_url)
        .expect("servidor local");

    // El receptor ya tiene sus propias croquetas (versión 1), con otro identificador.
    let mine = receiver
        .capture_from_ocr_text(CROQUETAS_V1)
        .expect("croquetas del receptor");

    // Versión 2 del emisor: mismo título, cantidades distintas -> conflicto con cambios.
    let v2 = sender.capture_from_ocr_text(CROQUETAS_V2).expect("v2");
    assert_ne!(v2.doc.id, mine.doc.id);
    let link_v2 = sender
        .create_share_link(request(&[&v2], "Tía Pili"))
        .await
        .expect("enlace v2");
    let open_v2 = || async {
        ready(
            receiver
                .preview_import(ImportSourceDto::Text {
                    text: link_v2.share_url.clone(),
                })
                .await
                .expect("vista previa v2"),
        )
    };

    let preview = open_v2().await;
    let conflict = serde_json::to_value(&preview.recipes[0].conflict).expect("json");
    assert_eq!(conflict["kind"], "changed");
    assert_eq!(conflict["existing_recipe_id"], mine.doc.id.as_str());
    assert_eq!(conflict["matched_by"], "slug_and_title");

    // "Guardar" sin elegir opción no escribe nada y pide una decisión.
    let unresolved = receiver
        .apply_import(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::Save),
        )
        .expect_err("falta decisión");
    assert_eq!(sharing_code(&unresolved), "conflict_unresolved");
    assert_eq!(receiver.list_recipes().expect("lista").len(), 4);

    // "No importarla": la receta local queda como estaba.
    let skipped = receiver
        .apply_import(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::Skip),
        )
        .expect("omitir");
    assert_eq!((skipped.skipped, skipped.saved.len()), (1, 0));
    assert_eq!(receiver.list_recipes().expect("lista").len(), 4);

    // "Guardar como variante familiar": se conserva la local y se añade la recibida vinculada a ella.
    let preview = open_v2().await;
    let variant = receiver
        .apply_import(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::SaveAsFamilyVariant),
        )
        .expect("variante");
    assert_eq!(variant.saved_as_variant, 1);
    let variant_card = &variant.saved[0];
    assert_eq!(
        variant_card.variant_of_recipe_id.as_deref(),
        Some(mine.doc.id.as_str())
    );
    assert_eq!(variant_card.shared_by.as_deref(), Some("Tía Pili"));
    assert_ne!(variant_card.doc.id, mine.doc.id);
    let after_variant = receiver.list_recipes().expect("lista");
    assert_eq!(after_variant.len(), 5);
    let untouched = after_variant
        .iter()
        .find(|card| card.doc.id == mine.doc.id)
        .expect("receta local");
    assert_eq!(untouched.doc, mine.doc);

    // Volver a abrir el mismo enlace: ahora ya existe con el mismo contenido (la variante).
    let preview = open_v2().await;
    assert_eq!(conflict_kinds(&preview), ["identical"]);
    let again = receiver
        .apply_import(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::Save),
        )
        .expect("duplicado exacto");
    assert_eq!((again.already_present, again.saved.len()), (1, 0));
    assert_eq!(receiver.list_recipes().expect("lista").len(), 5);

    // Versión 3: "Actualizar mi receta" sustituye la local conservando su identificador.
    let v3 = sender.capture_from_ocr_text(CROQUETAS_V3).expect("v3");
    let link_v3 = sender
        .create_share_link(request(&[&v3], "Tía Pili"))
        .await
        .expect("enlace v3");
    let preview = ready(
        receiver
            .preview_import(ImportSourceDto::Text {
                text: link_v3.share_url.clone(),
            })
            .await
            .expect("vista previa v3"),
    );
    assert_eq!(conflict_kinds(&preview), ["changed"]);
    let updated = receiver
        .apply_import(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::UpdateExisting),
        )
        .expect("actualizar");
    assert_eq!(updated.updated, 1);
    assert_eq!(updated.saved[0].doc.id, mine.doc.id);
    assert_eq!(
        updated.saved[0].doc.ingredients.len(),
        v3.doc.ingredients.len()
    );
    assert_eq!(updated.saved[0].doc.steps.len(), 3);
    assert_eq!(receiver.list_recipes().expect("lista").len(), 5);
}

#[tokio::test]
async fn phase7_cocina_file_and_direct_qr_work_without_any_server() {
    let sender = TauriCoreState::new_in_memory_seeded().expect("emisor");
    let receiver = TauriCoreState::new_in_memory_seeded().expect("receptor");
    let fast = Argon2BackupParams::interactive_fast();

    let starters = sender.list_recipes().expect("recetas iniciales");
    let croquetas = sender
        .capture_from_ocr_text(CROQUETAS_V1)
        .expect("croquetas");
    let natillas = sender
        .capture_from_ocr_text(
            "Natillas caseras (4 personas)\nIngredientes:\n- 500 ml de leche entera\n- 3 huevos\n- 80 g de azúcar\nPreparación:\n1. Calentar y remover 12 minutos a fuego suave.",
        )
        .expect("natillas");

    // 1. Archivo `.cocina` con 3 recetas, escrito en disco con nombre libre.
    let dir = std::env::temp_dir().join(format!(
        "cocinametu-phase7-{}",
        recetario_domain::new_uuid_v7()
    ));
    std::fs::create_dir_all(&dir).expect("carpeta temporal");
    let pack = request(&[&starters[0], &croquetas, &natillas], "Mamá");

    let plain = sender
        .export_cocina_file_with_params(&pack, None, Some(&dir), fast)
        .expect("exportar");
    assert!(!plain.password_protected);
    assert_eq!(plain.recipe_count, 3);
    assert_eq!(plain.bytes_b64, None);
    let plain_path = plain.saved_path.clone().expect("ruta");
    assert!(
        plain.filename.ends_with("-y-2-mas.cocina"),
        "{}",
        plain.filename
    );
    let plain_bytes = std::fs::read(&plain_path).expect("leer archivo");
    assert_eq!(plain_bytes.len(), plain.byte_length);
    assert_eq!(&plain_bytes[..8], b"COCINA01");

    // Exportar otra vez no sobrescribe el archivo anterior.
    let second = sender
        .export_cocina_file_with_params(&pack, Some("  "), Some(&dir), fast)
        .expect("exportar de nuevo");
    assert_ne!(second.saved_path, plain.saved_path);
    assert!(!second.password_protected);

    // Sin carpeta de destino, el contenido se devuelve para descargarlo desde la interfaz.
    let in_memory = sender
        .export_cocina_file_with_params(&pack, None, None, fast)
        .expect("exportar en memoria");
    assert_eq!(in_memory.saved_path, None);
    assert!(in_memory.bytes_b64.is_some());

    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let preview = ready(
        receiver
            .preview_import(ImportSourceDto::CocinaFile {
                bytes_b64: b64(&plain_bytes),
                passphrase: None,
            })
            .await
            .expect("abrir archivo"),
    );
    assert_eq!(preview.shared_by.as_deref(), Some("Mamá"));
    assert_eq!(conflict_kinds(&preview), ["identical", "new", "new"]);

    // Selección individual: solo se guardan las natillas.
    let only_natillas = [ImportDecisionDto {
        index: 2,
        choice: ImportChoiceDto::Save,
    }];
    let result = receiver
        .apply_import(&preview.import_token, &only_natillas)
        .expect("guardar una");
    assert_eq!((result.saved_new, result.skipped), (1, 2));
    assert_eq!(result.saved[0].doc.title, natillas.doc.title);
    assert_eq!(receiver.list_recipes().expect("lista").len(), 4);

    // 2. Archivo con contraseña: sin ella se pide, con otra se rechaza y con la correcta se abre.
    let protected = sender
        .export_cocina_file_with_params(&pack, Some("pimentón-dulce"), Some(&dir), fast)
        .expect("exportar con contraseña");
    assert!(protected.password_protected);
    let protected_bytes = std::fs::read(protected.saved_path.expect("ruta")).expect("leer");
    assert_eq!(&protected_bytes[..8], b"COCINAE1");
    assert!(!protected_bytes.windows(9).any(|w| w == b"Croquetas"));

    let open_protected = |passphrase: Option<&str>| {
        receiver.preview_import(ImportSourceDto::CocinaFile {
            bytes_b64: b64(&protected_bytes),
            passphrase: passphrase.map(str::to_string),
        })
    };
    assert!(matches!(
        open_protected(None).await.expect("sin contraseña"),
        ImportPreviewOutcomeDto::PassphraseRequired
    ));
    assert!(matches!(
        open_protected(Some("otra"))
            .await
            .expect("contraseña incorrecta"),
        ImportPreviewOutcomeDto::WrongPassphrase
    ));
    let preview = ready(
        open_protected(Some("pimentón-dulce"))
            .await
            .expect("correcta"),
    );
    assert_eq!(conflict_kinds(&preview), ["identical", "new", "identical"]);

    // 3. Archivos que no son de CocinameTu o están dañados.
    let not_cocina = receiver
        .preview_import(ImportSourceDto::CocinaFile {
            bytes_b64: b64(b"%PDF-1.7 esto es otro tipo de archivo"),
            passphrase: None,
        })
        .await
        .expect_err("otro formato");
    assert_eq!(sharing_code(&not_cocina), "not_a_cocina_file");
    let truncated = receiver
        .preview_import(ImportSourceDto::CocinaFile {
            bytes_b64: b64(&plain_bytes[..plain_bytes.len() / 2]),
            passphrase: None,
        })
        .await
        .expect_err("archivo cortado");
    assert_eq!(sharing_code(&truncated), "damaged_file");

    // 4. QR directo: una receta pasa de pantalla a pantalla como texto `COCINA1:`.
    let qr = sender
        .encode_offline_qr(&croquetas.doc.id, Some("Mamá"))
        .expect("QR");
    assert!(qr.fits);
    assert!(qr.byte_length <= qr.max_bytes);
    assert!(!qr.path_d.is_empty());
    let scanned_text = encode_offline_recipe_qr(&croquetas.doc, Some("Mamá"))
        .expect("contenido del QR")
        .payload;
    assert_eq!(scanned_text.len(), qr.byte_length);

    let preview = ready(
        receiver
            .preview_import(ImportSourceDto::Text {
                text: scanned_text.clone(),
            })
            .await
            .expect("leer QR"),
    );
    assert_eq!(preview.shared_by.as_deref(), Some("Mamá"));
    assert_eq!(conflict_kinds(&preview), ["new"]);
    let result = receiver
        .apply_import(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::Save),
        )
        .expect("guardar QR");
    assert_eq!(result.saved_new, 1);
    let saved = &result.saved[0];
    assert_eq!(saved.doc.title, croquetas.doc.title);
    assert_eq!(saved.doc.ingredients.len(), croquetas.doc.ingredients.len());
    assert!(saved.doc.has_same_content_ignoring_ids(&croquetas.doc));
    assert_eq!(saved.shared_by.as_deref(), Some("Mamá"));

    // Escanear el mismo QR otra vez no duplica la receta, aunque el QR no lleve identificadores.
    let preview = ready(
        receiver
            .preview_import(ImportSourceDto::Text { text: scanned_text })
            .await
            .expect("leer QR de nuevo"),
    );
    assert_eq!(conflict_kinds(&preview), ["identical"]);

    // Un QR ilegible y una receta que ya no existe.
    let bad_qr = receiver
        .preview_import(ImportSourceDto::Text {
            text: "COCINA1:esto-no-es-una-receta".to_string(),
        })
        .await
        .expect_err("QR inválido");
    assert_eq!(sharing_code(&bad_qr), "invalid_qr");
    let missing = sender
        .encode_offline_qr("no-existe", None)
        .expect_err("receta inexistente");
    assert_eq!(sharing_code(&missing), "recipe_not_found");
    let empty = sender
        .build_share_bundle(&ShareRequestDto::default())
        .expect_err("sin recetas");
    assert_eq!(sharing_code(&empty), "no_recipes");

    std::fs::remove_dir_all(&dir).expect("limpiar carpeta temporal");
}

#[tokio::test]
async fn mailbox_keypair_survives_restart() {
    let (base_url, server_handle) = spawn_relay().await;
    let dir = std::env::temp_dir().join(format!("app26-restart-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");

    let invite = {
        let organizer =
            TauriCoreState::open_at_path(db_path.clone(), None).expect("open organizer");
        organizer
            .set_relay_base_url(&base_url)
            .expect("relay local");
        organizer
            .create_collaborative_mailbox_via_relay("libro-abuela-persistente")
            .await
            .expect("crear buzón")
    };

    // Un familiar envía una receta antes de que el organizador vuelva a abrir la app.
    let sender = TauriCoreState::new_in_memory_seeded().expect("sender");
    let recipe = sender
        .capture_from_ocr_text(CROQUETAS_V1)
        .expect("croquetas")
        .doc;
    let (box_id, _) = sender
        .submit_to_mailbox_via_relay(&invite, &recipe)
        .await
        .expect("enviar al buzón");
    assert_eq!(box_id, "libro-abuela-persistente");

    // Reabrir sobre la misma base SQLite: debe reconstruir el par X-Wing desde la semilla de 32 bytes y descifrar el sobre.
    let reopened = TauriCoreState::open_at_path(db_path, None).expect("reopen organizer");
    let pickup = reopened
        .pickup_collaborative_mailbox("libro-abuela-persistente")
        .await
        .expect("recoger tras reinicio");
    assert!(pickup.unreadable_items.is_empty());
    let preview = pickup.preview.expect("preview tras reinicio");
    assert_eq!(preview.recipes.len(), 1);
    assert_eq!(preview.recipes[0].card.doc.title, recipe.title);

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn recreating_mailbox_keeps_first_keypair() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_handler = Arc::clone(&calls);
    let mock_router = Router::new().route(
        "/v1/mailbox",
        post(move || {
            let n = calls_handler.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    (
                        StatusCode::CREATED,
                        r#"{"box_id":"libro-abuela","pubkey_bytes":1216}"#,
                    )
                } else {
                    (
                        StatusCode::CONFLICT,
                        r#"{"error":"mailbox_already_exists","detail":"ya existe"}"#,
                    )
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let app = TauriCoreState::new_in_memory_seeded().expect("state");
    app.set_relay_base_url(&base_url).expect("relay local");
    let recipe = app.list_recipes().expect("list").remove(0).doc;

    let invite = app
        .create_collaborative_mailbox_via_relay("libro-abuela")
        .await
        .expect("primer buzón");
    assert!(app
        .submit_to_collaborative_mailbox(&invite, &recipe)
        .is_ok());

    let second_err = app
        .create_collaborative_mailbox_via_relay("libro-abuela")
        .await
        .expect_err("el 409 debe informar nombre en uso");
    assert_eq!(sharing_code(&second_err), "mailbox_id_taken");
    assert!(
        app.submit_to_collaborative_mailbox(&invite, &recipe)
            .is_ok(),
        "la clave del primer buzón debe seguir intacta tras el 409"
    );

    server_handle.abort();
}

#[tokio::test]
async fn mailbox_network_failure_on_first_creation_leaves_no_trace() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead_url = format!("http://{}", listener.local_addr().expect("addr"));
    drop(listener);

    let dir = std::env::temp_dir().join(format!("app26-netfail-{}", new_uuid_v7()));
    let db_path = dir.join("recetario.sqlite");
    let app = TauriCoreState::open_at_path(db_path.clone(), None).expect("open");
    app.set_relay_base_url(&dead_url).expect("dead relay");

    let err = app
        .create_collaborative_mailbox_via_relay("buzon-sin-red")
        .await
        .expect_err("fallo de red en primera creación");
    assert_eq!(sharing_code(&err), "mailbox_not_registered");
    assert!(app
        .list_collaborative_mailboxes(true)
        .await
        .expect("list")
        .is_empty());

    let db = recetario_db::Database::open(&db_path).expect("open raw db");
    assert!(db
        .list_collaborative_mailboxes()
        .expect("list db")
        .is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mailbox_e2e_organizer_pickup_and_confirmation() {
    let (base_url, server_handle) = spawn_relay().await;
    let organizer = TauriCoreState::new_in_memory_seeded().expect("organizer");
    organizer
        .set_relay_base_url(&base_url)
        .expect("relay local");
    let initial_count = organizer.list_recipes().expect("initial").len();

    let invite = organizer
        .create_collaborative_mailbox_via_relay("navidad-familia")
        .await
        .expect("A crea buzón");

    let sender = TauriCoreState::new_in_memory_seeded().expect("sender B");
    let sent_recipe = sender
        .capture_from_ocr_text(CROQUETAS_V1)
        .expect("croquetas")
        .doc;
    sender
        .submit_to_mailbox_via_relay(&invite, &sent_recipe)
        .await
        .expect("B envía receta");

    let mailboxes = organizer
        .list_collaborative_mailboxes(true)
        .await
        .expect("listar buzones");
    assert_eq!(mailboxes.len(), 1);
    assert_eq!(mailboxes[0].pending_count, Some(1));
    let saved = organizer
        .list_collaborative_mailboxes(false)
        .await
        .expect("listar sin red");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].pending_count, None);

    let pickup = organizer
        .pickup_collaborative_mailbox("navidad-familia")
        .await
        .expect("A recoge sobres");
    assert!(pickup.unreadable_items.is_empty());
    let preview = pickup.preview.expect("vista previa con receta");
    assert_eq!(preview.recipes.len(), 1);
    assert_eq!(preview.recipes[0].card.doc.title, sent_recipe.title);
    // Antes de confirmar, no se ha guardado nada en el recetario local.
    assert_eq!(
        organizer.list_recipes().expect("count").len(),
        initial_count
    );

    let saved = organizer
        .confirm_mailbox_pickup(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::Save),
        )
        .await
        .expect("confirmar recepción");
    assert_eq!(saved.saved_new, 1);
    assert_eq!(
        organizer.list_recipes().expect("count after").len(),
        initial_count + 1
    );

    // Tras confirmar, el listado del servidor queda vacío.
    let mailboxes = organizer
        .list_collaborative_mailboxes(true)
        .await
        .expect("listar buzones tras confirmar");
    assert_eq!(mailboxes[0].pending_count, Some(0));

    // Sin el secreto del organizador el servidor no lista los envíos.
    let anonymous = reqwest::Client::new()
        .get(format!("{base_url}/v1/mailbox/navidad-familia/items"))
        .send()
        .await
        .expect("GET items sin secreto");
    assert_eq!(anonymous.status(), reqwest::StatusCode::FORBIDDEN);

    server_handle.abort();
}

#[tokio::test]
async fn mailbox_unreadable_envelope_does_not_block_valid_items() {
    let (base_url, server_handle) = spawn_relay().await;
    let organizer = TauriCoreState::new_in_memory_seeded().expect("organizer");
    organizer
        .set_relay_base_url(&base_url)
        .expect("relay local");
    let initial_count = organizer.list_recipes().expect("initial").len();

    let invite = organizer
        .create_collaborative_mailbox_via_relay("libro-mixto")
        .await
        .expect("crear buzón");

    let sender = TauriCoreState::new_in_memory_seeded().expect("sender");
    let r1 = sender
        .capture_from_ocr_text(CROQUETAS_V1)
        .expect("croquetas")
        .doc;
    let r2 = sender
        .capture_from_ocr_text(
            "Natillas caseras (4 personas)\nIngredientes:\n- 500 ml de leche entera\n- 3 huevos\n- 80 g de azúcar\nPreparación:\n1. Calentar y remover 12 minutos a fuego suave.",
        )
        .expect("natillas")
        .doc;

    sender
        .submit_to_mailbox_via_relay(&invite, &r1)
        .await
        .expect("envío 1");
    // Depositar un sobre dañado / sellado con otra clave (suficientemente largo para pasar el mínimo HTTP).
    let garbage_envelope = vec![0xA5_u8; 1_200];
    let corrupt_resp = reqwest::Client::new()
        .post(format!("{base_url}/v1/mailbox/libro-mixto/items"))
        .header("content-type", "application/octet-stream")
        .body(garbage_envelope)
        .send()
        .await
        .expect("POST sobre corrupto");
    assert_eq!(corrupt_resp.status(), reqwest::StatusCode::CREATED);

    sender
        .submit_to_mailbox_via_relay(&invite, &r2)
        .await
        .expect("envío 2");

    let pickup = organizer
        .pickup_collaborative_mailbox("libro-mixto")
        .await
        .expect("recoger buzón sin pánico");
    assert_eq!(pickup.total_fetched, 3);
    assert_eq!(pickup.unreadable_items.len(), 1);
    assert!(pickup.unreadable_items[0]
        .reason
        .to_lowercase()
        .contains("no se pudo leer"));

    let preview = pickup
        .preview
        .expect("los 2 sobres válidos llegan a vista previa");
    assert_eq!(preview.recipes.len(), 2);

    let saved = organizer
        .confirm_mailbox_pickup(
            &preview.import_token,
            &all_with(&preview, ImportChoiceDto::Save),
        )
        .await
        .expect("importar los válidos");
    assert_eq!(saved.saved_new, 2);
    assert_eq!(
        organizer.list_recipes().expect("count").len(),
        initial_count + 2
    );

    server_handle.abort();
}

#[tokio::test]
async fn mailbox_list_oversized_response_is_rejected() {
    let mock_router = Router::new()
        .route(
            "/v1/mailbox",
            post(|| async {
                (
                    StatusCode::CREATED,
                    r#"{"box_id":"buzon-grande","pubkey_bytes":1216}"#,
                )
            }),
        )
        .route(
            "/v1/mailbox/{box_id}/items",
            get(|| async {
                let big = vec![b' '; MAX_MAILBOX_LIST_BYTES + 2048];
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(big))
                    .expect("oversized response")
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let organizer = TauriCoreState::new_in_memory_seeded().expect("organizer");
    organizer
        .set_relay_base_url(&base_url)
        .expect("relay local");
    organizer
        .create_collaborative_mailbox_via_relay("buzon-grande")
        .await
        .expect("crear buzón");

    let err = organizer
        .pickup_collaborative_mailbox("buzon-grande")
        .await
        .expect_err("respuesta mayor que el límite debe rechazarse");
    assert_eq!(sharing_code(&err), "too_large");

    server_handle.abort();
}

#[tokio::test]
async fn mailbox_registration_and_listing_carry_the_owner_token() {
    let registered = Arc::new(Mutex::new(None::<String>));
    let listed_with = Arc::new(Mutex::new(None::<String>));
    let registered_handler = Arc::clone(&registered);
    let listed_handler = Arc::clone(&listed_with);
    let mock_router = Router::new()
        .route(
            "/v1/mailbox",
            post(move |body: String| async move {
                if let Ok(mut slot) = registered_handler.lock() {
                    *slot = Some(body);
                }
                (
                    StatusCode::CREATED,
                    r#"{"box_id":"libro-token","pubkey_bytes":1216}"#,
                )
            }),
        )
        .route(
            "/v1/mailbox/{box_id}/items",
            get(move |headers: HeaderMap| async move {
                if let Ok(mut slot) = listed_handler.lock() {
                    *slot = headers
                        .get("x-delete-secret")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                }
                (StatusCode::FORBIDDEN, r#"{"error":"x","detail":"x"}"#)
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let organizer = TauriCoreState::new_in_memory_seeded().expect("organizer");
    organizer
        .set_relay_base_url(&base_url)
        .expect("relay local");
    organizer
        .create_collaborative_mailbox_via_relay("libro-token")
        .await
        .expect("crear buzón");
    let err = organizer
        .pickup_collaborative_mailbox("libro-token")
        .await
        .expect_err("el 403 se informa como buzón no accesible");
    assert_eq!(sharing_code(&err), "mailbox_forbidden");

    let body = registered
        .lock()
        .expect("registro")
        .clone()
        .expect("cuerpo del registro");
    let request: RegisterMailboxRequest = serde_json::from_str(&body).expect("json");
    let hash = decode_base64url(&request.owner_token_hash_b64.expect("huella enviada"))
        .expect("base64url");
    assert_eq!(hash.len(), 32);
    let secret = listed_with
        .lock()
        .expect("listado")
        .clone()
        .expect("cabecera del listado");
    let secret = decode_base64url(&secret).expect("base64url");
    assert_eq!(blake3_256(&secret).as_slice(), hash.as_slice());

    server_handle.abort();
}
