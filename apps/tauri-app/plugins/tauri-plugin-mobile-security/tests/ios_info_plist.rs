use std::path::{Path, PathBuf};

fn extract_plist_string_value(plist_xml: &str, key: &str) -> Option<String> {
    let key_tag = format!("<key>{key}</key>");
    let key_idx = plist_xml.find(&key_tag)?;
    let after_key = &plist_xml[key_idx + key_tag.len()..];
    let start_tag = "<string>";
    let end_tag = "</string>";
    let start_idx = after_key.find(start_tag)? + start_tag.len();
    let rest = &after_key[start_idx..];
    let end_idx = rest.find(end_tag)?;
    Some(rest[..end_idx].trim().to_string())
}

fn assert_plist_declares_spanish_face_id_usage(path: &Path) {
    let content = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("no se pudo leer {}: {e}", path.display()));
    let value = extract_plist_string_value(&content, "NSFaceIDUsageDescription")
        .unwrap_or_else(|| panic!("falta NSFaceIDUsageDescription en {}", path.display()));

    assert!(
        !value.is_empty(),
        "NSFaceIDUsageDescription está vacío en {}",
        path.display()
    );
    let lower = value.to_lowercase();
    assert!(
        lower.contains("para ") || lower.contains("tus ") || lower.contains("recetas"),
        "NSFaceIDUsageDescription debe estar en español en {}, encontrado: {value:?}",
        path.display()
    );
}

#[test]
fn ios_info_plists_declare_non_empty_spanish_face_id_usage_description() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src_tauri_dir = manifest_dir.join("../../src-tauri");

    let source_plist = src_tauri_dir.join("Info.ios.plist");
    let generated_plist = src_tauri_dir.join("gen/apple/recetario-tauri-app_iOS/Info.plist");

    assert_plist_declares_spanish_face_id_usage(&source_plist);
    assert_plist_declares_spanish_face_id_usage(&generated_plist);
}
