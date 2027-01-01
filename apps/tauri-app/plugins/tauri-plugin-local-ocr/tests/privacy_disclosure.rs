use std::fs;
use std::path::PathBuf;

#[test]
fn mlkit_dependency_is_disclosed_in_privacy_docs() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let gradle_path = manifest_dir.join("android/build.gradle.kts");
    let gradle_contents =
        fs::read_to_string(&gradle_path).expect("android/build.gradle.kts should exist");

    if !gradle_contents.contains("com.google.mlkit") {
        return;
    }

    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("plugin should reside under apps/tauri-app/plugins/<plugin>");

    let readme_path = workspace_root.join("README.md");
    let readme = fs::read_to_string(&readme_path).expect("README.md should exist");
    assert!(
        readme.contains("## Privacidad") && readme.contains("Datos que salen del dispositivo"),
        "README.md debe incluir el apartado de privacidad y datos que salen del dispositivo"
    );
    assert!(
        readme.contains("ML Kit") && readme.to_lowercase().contains("diagnóstico"),
        "README.md debe declarar el uso de ML Kit y los datos de diagnóstico enviados a Google"
    );
    assert!(
        readme.contains("https://developers.google.com/ml-kit/android-data-disclosure"),
        "README.md debe enlazar la página oficial de divulgación de datos de ML Kit"
    );

    let spec_path = workspace_root.join("SPEC.md");
    let spec = fs::read_to_string(&spec_path).expect("SPEC.md should exist");
    assert!(
        spec.contains("ML Kit") && spec.to_lowercase().contains("diagnóstico"),
        "SPEC.md debe mencionar que el SDK de ML Kit envía datos de diagnóstico a Google"
    );
}
