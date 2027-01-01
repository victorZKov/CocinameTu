/// Comandos que la webview puede invocar como `plugin:local-speech|<comando>`.
const COMMANDS: &[&str] = &["status", "prepare_model", "start", "stop", "cancel"];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .ios_path("ios")
        .build();
}
