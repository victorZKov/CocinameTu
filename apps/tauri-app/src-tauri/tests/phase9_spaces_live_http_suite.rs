//! Buzones compartidos de extremo a extremo: tres móviles (`TauriCoreState`) con su conexión HTTP real
//! contra un `relay-server` en un puerto local.

use recetario_db::{SpaceNoticeKind, SpaceStatus};
use recetario_domain::SourceType;
use recetario_relay_server::{build_relay_router, RelayAppState};
use recetario_tauri_app_lib::{RecipeCardDto, SpaceDto, TauriBoundaryError, TauriCoreState};
use tokio::net::TcpListener;

async fn spawn_relay() -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let base_url = format!("http://{}", listener.local_addr().expect("dirección local"));
    let app = build_relay_router(RelayAppState::new_in_memory());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base_url
}

fn phone(base_url: &str) -> TauriCoreState {
    let phone = TauriCoreState::new_in_memory_seeded().expect("móvil");
    phone.set_relay_base_url(base_url).expect("servidor local");
    phone
}

fn write(phone: &TauriCoreState, title: &str) -> String {
    let mut doc = phone.list_recipes().expect("recetas")[0].doc.rekeyed_copy();
    doc.title = title.to_string();
    phone
        .save_recipe(doc, SourceType::Manual)
        .expect("guardar")
        .doc
        .id
}

fn in_space(phone: &TauriCoreState, space_id: &str) -> Vec<RecipeCardDto> {
    let mut cards: Vec<_> = phone
        .list_recipes()
        .expect("recetas")
        .into_iter()
        .filter(|card| card.spaces.iter().any(|mark| mark.space_id == space_id))
        .collect();
    cards.sort_by(|a, b| a.doc.title.cmp(&b.doc.title));
    cards
}

fn titles(phone: &TauriCoreState, space_id: &str) -> Vec<String> {
    in_space(phone, space_id)
        .into_iter()
        .map(|card| card.doc.title)
        .collect()
}

fn view(phone: &TauriCoreState, space_id: &str) -> SpaceDto {
    phone
        .list_spaces()
        .expect("buzones")
        .into_iter()
        .find(|space| space.space_id == space_id)
        .expect("buzón")
}

fn member(phone: &TauriCoreState, space_id: &str, name: &str) -> String {
    view(phone, space_id)
        .members
        .into_iter()
        .find(|member| member.name == name)
        .expect("persona")
        .member_id
}

async fn sync(phone: &TauriCoreState) {
    let result = phone.spaces().expect("cliente").sync().await;
    assert!(!result.expect("sincronizar").offline);
}

async fn join(admin: &TauriCoreState, guest: &TauriCoreState, space_id: &str, name: &str) {
    let link = admin
        .spaces()
        .unwrap()
        .invite_link(space_id)
        .await
        .expect("enlace");
    guest
        .spaces()
        .unwrap()
        .request_join(&link, name)
        .await
        .expect("pedir la entrada");
    sync(admin).await;
    let request = view(admin, space_id).requests.remove(0);
    assert_eq!(request.name, name);
    admin
        .spaces()
        .unwrap()
        .admit(space_id, &request.member_id)
        .await
        .expect("aceptar");
    sync(guest).await;
    assert_eq!(view(guest, space_id).status, SpaceStatus::Active);
}

fn code(err: TauriBoundaryError) -> String {
    match err {
        TauriBoundaryError::Sharing { code, .. } => code,
        other => panic!("se esperaba un fallo con frase: {other:?}"),
    }
}

#[tokio::test]
async fn a_space_lives_from_creation_to_closing_over_http() {
    let base_url = spawn_relay().await;
    let (ana, luis, eva) = (phone(&base_url), phone(&base_url), phone(&base_url));

    let id = ana
        .spaces()
        .unwrap()
        .create("Familia Pérez", "Ana")
        .await
        .expect("crear")
        .space_id;
    let link = ana.spaces().unwrap().invite_link(&id).await.unwrap();
    assert!(link.starts_with(&format!("{base_url}/b/{id}#")));
    let preview = luis.spaces().unwrap().preview_invite(&link).await.unwrap();
    assert_eq!(preview.space_name, "Familia Pérez");
    join(&ana, &luis, &id, "Luis").await;

    // Subir, corregir y retirar.
    let paella = write(&luis, "Paella");
    luis.spaces()
        .unwrap()
        .put_recipe(&paella, &id)
        .await
        .unwrap();
    assert_eq!(view(&luis, &id).unsent_changes, 0);
    sync(&ana).await;
    assert_eq!(titles(&ana, &id), ["Paella"]);
    assert!(in_space(&ana, &id)[0].read_only);
    assert!(ana
        .list_space_notices()
        .unwrap()
        .iter()
        .any(|notice| notice.kind == SpaceNoticeKind::NewRecipes));
    let copy = ana
        .save_space_recipe_copy(&in_space(&ana, &id)[0].doc.id)
        .unwrap();

    let mut doc = in_space(&luis, &id)[0].doc.clone();
    doc.title = "Paella valenciana".to_string();
    luis.update_recipe(doc).unwrap();
    sync(&luis).await;
    sync(&ana).await;
    assert_eq!(titles(&ana, &id), ["Paella valenciana"]);

    // Otra persona encargada acepta a la tercera, y la tercera recibe lo anterior.
    ana.spaces()
        .unwrap()
        .set_admin(&id, &member(&ana, &id, "Luis"), true)
        .await
        .unwrap();
    sync(&luis).await;
    join(&luis, &eva, &id, "Eva").await;
    assert_eq!(titles(&eva, &id), ["Paella valenciana"]);

    // Al sacar a Eva cambia la clave; lo que se sube después solo lo reciben los demás.
    sync(&ana).await;
    ana.spaces()
        .unwrap()
        .remove(&id, &member(&ana, &id, "Eva"))
        .await
        .unwrap();
    let flan = write(&ana, "Flan");
    ana.spaces().unwrap().put_recipe(&flan, &id).await.unwrap();
    sync(&eva).await;
    assert_eq!(view(&eva, &id).status, SpaceStatus::Removed);
    assert!(titles(&eva, &id).is_empty());
    sync(&luis).await;
    assert_eq!(titles(&luis, &id), ["Flan", "Paella valenciana"]);

    luis.spaces()
        .unwrap()
        .retire_recipe(&paella, &id)
        .await
        .unwrap();
    sync(&ana).await;
    assert_eq!(titles(&ana, &id), ["Flan"]);
    assert!(ana
        .list_recipes()
        .unwrap()
        .iter()
        .any(|card| card.doc.id == copy && !card.read_only));

    // Ana sale; Luis abre la clave nueva al sincronizar y sigue subiendo recetas.
    ana.spaces().unwrap().leave(&id).await.unwrap();
    assert_eq!(view(&ana, &id).status, SpaceStatus::Left);
    sync(&luis).await;
    let soup = write(&luis, "Sopa");
    luis.spaces().unwrap().put_recipe(&soup, &id).await.unwrap();
    assert_eq!(view(&luis, &id).unsent_changes, 0);
}

#[tokio::test]
async fn rejecting_renewing_and_closing_over_http() {
    let base_url = spawn_relay().await;
    let (ana, luis) = (phone(&base_url), phone(&base_url));
    let id = ana
        .spaces()
        .unwrap()
        .create("Amigos", "Ana")
        .await
        .unwrap()
        .space_id;
    let old_link = ana.spaces().unwrap().invite_link(&id).await.unwrap();

    let spaces = luis.spaces().unwrap();
    spaces.request_join(&old_link, "Luis").await.unwrap();
    spaces.cancel_join(&id).await.unwrap();
    assert!(luis.list_spaces().unwrap().is_empty());
    spaces.request_join(&old_link, "Luis").await.unwrap();
    sync(&ana).await;
    let request = view(&ana, &id).requests.remove(0);
    ana.spaces()
        .unwrap()
        .reject(&id, &request.member_id)
        .await
        .unwrap();
    sync(&luis).await;
    assert_eq!(view(&luis, &id).status, SpaceStatus::Rejected);

    ana.spaces().unwrap().renew_invite(&id).await.unwrap();
    assert_eq!(
        code(spaces.preview_invite(&old_link).await.unwrap_err()),
        "space_invite_invalid"
    );
    join(&ana, &luis, &id, "Luis").await;
    let recipe = write(&ana, "Migas");
    ana.spaces()
        .unwrap()
        .put_recipe(&recipe, &id)
        .await
        .unwrap();
    sync(&luis).await;
    assert_eq!(titles(&luis, &id), ["Migas"]);

    ana.spaces().unwrap().close(&id).await.unwrap();
    sync(&luis).await;
    assert_eq!(view(&luis, &id).status, SpaceStatus::Closed);
    assert!(titles(&luis, &id).is_empty());
}
