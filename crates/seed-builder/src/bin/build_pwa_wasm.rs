#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use seed_builder::{default_culinary_substitutions, default_food_catalog};
use serde::Serialize;

#[derive(Serialize)]
struct EmbeddedPwaSeed {
    foods: Vec<recetario_domain::FoodCatalogEntry>,
    substitutions: Vec<recetario_domain::CulinarySubstitution>,
}

fn run() -> Result<(), String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .ok_or_else(|| "no se pudo resolver la raíz del workspace".to_string())?;

    // 1. Exportar semilla nutricional JSON para wasm-web en apps/web-pwa/src/generated/catalog_seed.json
    let gen_dir = workspace_root.join("apps/web-pwa/src/generated");
    fs::create_dir_all(&gen_dir).map_err(|e| format!("error creando {gen_dir:?}: {e}"))?;
    let seed_payload = EmbeddedPwaSeed {
        foods: default_food_catalog(),
        substitutions: default_culinary_substitutions(),
    };
    let seed_json = serde_json::to_vec(&seed_payload)
        .map_err(|e| format!("error serializando semilla PWA: {e}"))?;
    fs::write(gen_dir.join("catalog_seed.json"), seed_json)
        .map_err(|e| format!("error escribiendo catalog_seed.json: {e}"))?;

    // 2. Generar bindings ES module + TypeScript + .wasm con wasm-bindgen-cli-support (sin binarios globales)
    let release_wasm = workspace_root.join("target/wasm32-unknown-unknown/release/wasm_web.wasm");
    let debug_wasm = workspace_root.join("target/wasm32-unknown-unknown/debug/wasm_web.wasm");
    let input_wasm = if release_wasm.exists() {
        release_wasm
    } else if debug_wasm.exists() {
        debug_wasm
    } else {
        return Err(
            "no existe wasm_web.wasm; ejecuta antes `cargo build -p wasm-web --target wasm32-unknown-unknown --release`"
                .to_string(),
        );
    };

    let out_dir = workspace_root.join("apps/web-pwa/src/wasm-pkg");
    fs::create_dir_all(&out_dir).map_err(|e| format!("error creando {out_dir:?}: {e}"))?;

    let mut bindgen = wasm_bindgen_cli_support::Bindgen::new();
    bindgen
        .input_path(&input_wasm)
        .web(true)
        .map_err(|e| format!("error configurando target web en wasm-bindgen: {e}"))?
        .typescript(true)
        .generate(&out_dir)
        .map_err(|e| format!("error generando paquete wasm-web: {e}"))?;

    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("build_pwa_wasm: {msg}");
            ExitCode::FAILURE
        }
    }
}
