use recetario_book_engine::{BindingType, BookTemplateStyle, TrimSize};
use recetario_domain::{
    Difficulty, DishCategory, ImportConflict, RecipeDocV1, ScaledRecipe, ScalingMode,
    SubstitutionGoal,
};
use recetario_heuristic_nlp::WrittenRecipe;
use recetario_tauri_app_lib::{
    BackupStatusDto, BookPreviewDto, BookSpecInputDto, CocinaFileExportDto,
    CompiledBookDownloadDto, HybridSearchResponseDto, ImportChoiceDto, ImportDecisionDto,
    ImportPreviewDto, ImportPreviewOutcomeDto, ImportResultDto, ImportSourceDto, LinkedBrowserDto,
    NutritionPerServingDto, OfflineQrDto, PrintQuoteDto, RecipeCardDto, ShareLinkDto,
    ShareRequestDto, VariantSuggestionDto,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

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
    assert_roundtrip::<Vec<TrimSize>>(
        "trim-size.json",
        include_str!("../../../../contract-fixtures/trim-size.json"),
    )?;
    assert_roundtrip::<Vec<BindingType>>(
        "binding-type.json",
        include_str!("../../../../contract-fixtures/binding-type.json"),
    )?;
    assert_roundtrip::<Vec<BookTemplateStyle>>(
        "book-template-style.json",
        include_str!("../../../../contract-fixtures/book-template-style.json"),
    )?;
    assert_roundtrip::<Vec<Difficulty>>(
        "difficulty.json",
        include_str!("../../../../contract-fixtures/difficulty.json"),
    )?;
    assert_roundtrip::<Vec<DishCategory>>(
        "dish-category.json",
        include_str!("../../../../contract-fixtures/dish-category.json"),
    )?;
    assert_roundtrip::<Vec<ScalingMode>>(
        "scaling-mode.json",
        include_str!("../../../../contract-fixtures/scaling-mode.json"),
    )?;
    assert_roundtrip::<Vec<SubstitutionGoal>>(
        "substitution-goal.json",
        include_str!("../../../../contract-fixtures/substitution-goal.json"),
    )?;
    assert_roundtrip::<Vec<ImportChoiceDto>>(
        "import-choice.json",
        include_str!("../../../../contract-fixtures/import-choice.json"),
    )?;

    Ok(())
}

#[cfg(feature = "desktop-wry")]
#[test]
fn unlock_way_fixture_matches_rust_serialization() -> Result<(), Box<dyn std::error::Error>> {
    use recetario_tauri_app_lib::setup::UnlockWay;

    let expected_unlock: Value = serde_json::from_str(include_str!(
        "../../../../contract-fixtures/unlock-way.json"
    ))?;
    let serialized_unlock = serde_json::to_value([
        UnlockWay::Face,
        UnlockWay::Finger,
        UnlockWay::FingerOrFace,
        UnlockWay::Code,
    ])?;
    assert_eq!(
        serialized_unlock, expected_unlock,
        "contrato JSON desalineado en fixture unlock-way.json"
    );
    Ok(())
}

#[test]
fn recipe_and_nutrition_dto_fixtures_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    assert_roundtrip::<WrittenRecipe>(
        "written-recipe.json",
        include_str!("../../../../contract-fixtures/written-recipe.json"),
    )?;
    assert_roundtrip::<RecipeDocV1>(
        "recipe-doc-v1.json",
        include_str!("../../../../contract-fixtures/recipe-doc-v1.json"),
    )?;
    assert_roundtrip::<RecipeCardDto>(
        "recipe-card-item.json",
        include_str!("../../../../contract-fixtures/recipe-card-item.json"),
    )?;
    assert_roundtrip::<ScaledRecipe>(
        "scaled-recipe.json",
        include_str!("../../../../contract-fixtures/scaled-recipe.json"),
    )?;
    assert_roundtrip::<NutritionPerServingDto>(
        "nutrition-per-serving.json",
        include_str!("../../../../contract-fixtures/nutrition-per-serving.json"),
    )?;
    assert_roundtrip::<VariantSuggestionDto>(
        "variant-suggestion.json",
        include_str!("../../../../contract-fixtures/variant-suggestion.json"),
    )?;
    assert_roundtrip::<HybridSearchResponseDto>(
        "hybrid-search-response.json",
        include_str!("../../../../contract-fixtures/hybrid-search-response.json"),
    )?;
    Ok(())
}

#[test]
fn book_and_backup_dto_fixtures_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    assert_roundtrip::<BookSpecInputDto>(
        "book-spec-input.json",
        include_str!("../../../../contract-fixtures/book-spec-input.json"),
    )?;
    assert_roundtrip::<BookPreviewDto>(
        "book-preview-state.json",
        include_str!("../../../../contract-fixtures/book-preview-state.json"),
    )?;
    assert_roundtrip::<CompiledBookDownloadDto>(
        "compiled-book-download.json",
        include_str!("../../../../contract-fixtures/compiled-book-download.json"),
    )?;
    assert_roundtrip::<PrintQuoteDto>(
        "print-quote.json",
        include_str!("../../../../contract-fixtures/print-quote.json"),
    )?;
    assert_roundtrip::<BackupStatusDto>(
        "backup-status.json",
        include_str!("../../../../contract-fixtures/backup-status.json"),
    )?;
    assert_roundtrip::<LinkedBrowserDto>(
        "linked-browser.json",
        include_str!("../../../../contract-fixtures/linked-browser.json"),
    )?;
    Ok(())
}

#[test]
fn sharing_and_import_dto_fixtures_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    assert_roundtrip::<ShareRequestDto>(
        "share-link-request.json",
        include_str!("../../../../contract-fixtures/share-link-request.json"),
    )?;
    assert_roundtrip::<ShareLinkDto>(
        "share-link.json",
        include_str!("../../../../contract-fixtures/share-link.json"),
    )?;
    assert_roundtrip::<CocinaFileExportDto>(
        "cocina-file-export.json",
        include_str!("../../../../contract-fixtures/cocina-file-export.json"),
    )?;
    assert_roundtrip::<OfflineQrDto>(
        "offline-qr.json",
        include_str!("../../../../contract-fixtures/offline-qr.json"),
    )?;
    assert_roundtrip::<Vec<ImportSourceDto>>(
        "import-source.json",
        include_str!("../../../../contract-fixtures/import-source.json"),
    )?;
    assert_roundtrip::<Vec<ImportConflict>>(
        "import-conflict.json",
        include_str!("../../../../contract-fixtures/import-conflict.json"),
    )?;
    assert_roundtrip::<ImportPreviewDto>(
        "import-preview.json",
        include_str!("../../../../contract-fixtures/import-preview.json"),
    )?;
    assert_roundtrip::<Vec<ImportPreviewOutcomeDto>>(
        "import-preview-outcome.json",
        include_str!("../../../../contract-fixtures/import-preview-outcome.json"),
    )?;
    assert_roundtrip::<ImportDecisionDto>(
        "import-decision.json",
        include_str!("../../../../contract-fixtures/import-decision.json"),
    )?;
    assert_roundtrip::<ImportResultDto>(
        "import-result.json",
        include_str!("../../../../contract-fixtures/import-result.json"),
    )?;
    Ok(())
}
