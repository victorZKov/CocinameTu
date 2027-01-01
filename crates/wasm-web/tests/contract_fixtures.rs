use recetario_domain::{
    Difficulty, DishCategory, ImportConflict, RecipeDocV1, ScaledRecipe, ScalingMode,
    SubstitutionGoal,
};
use recetario_heuristic_nlp::WrittenRecipe;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use wasm_web::sharing::{
    WasmCocinaFileExport, WasmImportChoice, WasmImportDecision, WasmOfflineQrView, WasmRecipeCard,
};

fn assert_roundtrip<T>(name: &str, raw_json: &str) -> Result<(), Box<dyn std::error::Error>>
where
    T: DeserializeOwned + Serialize,
{
    let expected: Value = serde_json::from_str(raw_json)?;
    let parsed: T = serde_json::from_str(raw_json)?;
    let reserialized = serde_json::to_value(&parsed)?;
    assert_eq!(
        reserialized, expected,
        "contrato JSON desalineado en fixture {name}"
    );
    Ok(())
}

#[test]
fn enum_fixtures_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    assert_roundtrip::<Vec<Difficulty>>(
        "difficulty.json",
        include_str!("../../../contract-fixtures/difficulty.json"),
    )?;
    assert_roundtrip::<Vec<DishCategory>>(
        "dish-category.json",
        include_str!("../../../contract-fixtures/dish-category.json"),
    )?;
    assert_roundtrip::<Vec<ScalingMode>>(
        "scaling-mode.json",
        include_str!("../../../contract-fixtures/scaling-mode.json"),
    )?;
    assert_roundtrip::<Vec<SubstitutionGoal>>(
        "substitution-goal.json",
        include_str!("../../../contract-fixtures/substitution-goal.json"),
    )?;
    assert_roundtrip::<Vec<WasmImportChoice>>(
        "import-choice.json",
        include_str!("../../../contract-fixtures/import-choice.json"),
    )?;
    Ok(())
}

#[test]
fn shared_dto_fixtures_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    assert_roundtrip::<WrittenRecipe>(
        "written-recipe.json",
        include_str!("../../../contract-fixtures/written-recipe.json"),
    )?;
    assert_roundtrip::<RecipeDocV1>(
        "recipe-doc-v1.json",
        include_str!("../../../contract-fixtures/recipe-doc-v1.json"),
    )?;
    assert_roundtrip::<WasmRecipeCard>(
        "recipe-card-item.json",
        include_str!("../../../contract-fixtures/recipe-card-item.json"),
    )?;
    assert_roundtrip::<ScaledRecipe>(
        "scaled-recipe.json",
        include_str!("../../../contract-fixtures/scaled-recipe.json"),
    )?;
    assert_roundtrip::<WasmCocinaFileExport>(
        "cocina-file-export.json",
        include_str!("../../../contract-fixtures/cocina-file-export.json"),
    )?;
    assert_roundtrip::<WasmOfflineQrView>(
        "offline-qr.json",
        include_str!("../../../contract-fixtures/offline-qr.json"),
    )?;
    assert_roundtrip::<Vec<ImportConflict>>(
        "import-conflict.json",
        include_str!("../../../contract-fixtures/import-conflict.json"),
    )?;
    assert_roundtrip::<WasmImportDecision>(
        "import-decision.json",
        include_str!("../../../contract-fixtures/import-decision.json"),
    )?;
    Ok(())
}
