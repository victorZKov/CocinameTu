fn main() {
    tauri_plugin::Builder::new(&[])
        .android_path("android")
        .ios_path("ios")
        .build();

    #[cfg(target_os = "macos")]
    {
        if let Err(err) = tauri_plugin::mobile::update_info_plist(|plist| {
            if !plist.contains_key("NSFaceIDUsageDescription") {
                plist.insert(
                    "NSFaceIDUsageDescription".into(),
                    "Para confirmar tu identidad con Face ID al abrir tus recetas o copias de seguridad."
                        .into(),
                );
            }
        }) {
            println!(
                "cargo:warning=No se pudo actualizar NSFaceIDUsageDescription en Info.plist: {err}"
            );
        }
    }
}
