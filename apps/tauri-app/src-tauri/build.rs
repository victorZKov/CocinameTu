// Genera el contexto de Tauri (`OUT_DIR`, ACL de plugins e iconos) que consume `tauri::generate_context!()`.
// No enlaza con `webkit2gtk`, así que también se ejecuta en la compilación headless de CI sin la feature `desktop-wry`.
fn main() {
    tauri_build::build();
}
