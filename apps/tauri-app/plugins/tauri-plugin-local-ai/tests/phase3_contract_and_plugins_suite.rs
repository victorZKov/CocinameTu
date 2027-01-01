use std::sync::Arc;

use recetario_domain::{
    new_uuid_v7, BookChapterPlan, BookOutline, Difficulty, DishCategory, ExtractionEngine,
    FlavorProfile, IngredientItem, LocalAiCapability, LocalAiError, OnDeviceAssistant, RecipeDocV1,
    ScalingMode, StepItem, SubstitutionGoal,
};
use recetario_nutrition::FoodCatalogIndex;
use seed_builder::{default_culinary_substitutions, default_food_catalog};
use tauri_plugin_local_ai::{
    DesktopUnavailableAssistant, LocalAiOrchestrator, SimulatedAiMode, SimulatedOnDeviceAssistant,
};
use tauri_plugin_local_ocr::{DesktopOcrEngine, OcrImageRequest, OcrRecognizedBlock};
use tauri_plugin_mobile_security::{
    BiometricPromptRequest, DesktopSecurityEngine, MobileSecurityError,
};

const SAMPLE_OCR_RECIPE: &str = "
Crema de calabaza con nata de la abuela (4 personas)
Ingredientes:
- 600 g de calabaza
- 2 zanahorias
- 200 ml de nata para cocinar
- 2 cdas de AOVE
- 1 pizca de sal
Preparación:
1. Rehogar la calabaza y zanahoria con el AOVE 10 min.
2. Cubrir y cocer 20 minutos; añadir la nata y triturar.
";

fn test_catalog_and_subs() -> (
    Arc<FoodCatalogIndex>,
    Arc<Vec<recetario_domain::CulinarySubstitution>>,
) {
    (
        Arc::new(FoodCatalogIndex::new(default_food_catalog())),
        Arc::new(default_culinary_substitutions()),
    )
}

fn sample_llm_structured_draft() -> RecipeDocV1 {
    RecipeDocV1 {
        schema_version: 1,
        id: new_uuid_v7(),
        title: "Crema suave de calabaza con nata".to_string(),
        author_note: Some("Estructurada por Apple FoundationModels".to_string()),
        servings_base: 4,
        prep_minutes: 10,
        cook_minutes: 30,
        difficulty: Difficulty::Easy,
        category: DishCategory::Soup,
        flavors: FlavorProfile {
            sweet: 2,
            salty: 2,
            sour: 0,
            bitter: 0,
            umami: 2,
            spicy: 0,
        },
        // El LLM móvil devuelve cantidades pero NO gramos calculados: Rust los enriquece sin alucinaciones
        ingredients: vec![
            IngredientItem {
                id: new_uuid_v7(),
                display_text: "600 g de calabaza".to_string(),
                canonical_food_id: None,
                quantity_value: Some(600.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
            IngredientItem {
                id: new_uuid_v7(),
                display_text: "200 ml de nata para cocinar".to_string(),
                canonical_food_id: None,
                quantity_value: Some(200.0),
                quantity_unit: Some("ml".to_string()),
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
            IngredientItem {
                id: new_uuid_v7(),
                display_text: "2 cdas de AOVE".to_string(),
                canonical_food_id: None,
                quantity_value: Some(2.0),
                quantity_unit: Some("cdas".to_string()),
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
        ],
        steps: vec![StepItem {
            step_number: 1,
            instruction: "Cocer la calabaza 20 min y triturar con la nata.".to_string(),
            timer_seconds: Some(1200),
            temperature_celsius: None,
        }],
    }
}

#[test]
fn state_available_uses_local_os_llm_and_deterministically_enriches_grams() {
    let (catalog, subs) = test_catalog_and_subs();
    let draft = sample_llm_structured_draft();

    let sim = SimulatedOnDeviceAssistant::with_mode(SimulatedAiMode::available(
        LocalAiCapability::AppleFoundationModels,
        Ok(draft),
        Ok(vec![
            "Para aligerar esta crema, cambia la nata por leche evaporada fuera del fuego."
                .to_string(),
        ]),
        Ok(BookOutline {
            book_title_suggestion: Some("Cocina de Invierno".to_string()),
            chapters: vec![BookChapterPlan {
                title: "Cremas de la huerta".to_string(),
                subtitle: Some("Calientes y suaves".to_string()),
                recipe_ids: vec!["r1".to_string(), "r2".to_string()],
            }],
        }),
    ));

    let orchestrator = LocalAiOrchestrator::new(sim, catalog, subs);
    assert_eq!(
        orchestrator.capability(),
        LocalAiCapability::AppleFoundationModels
    );

    let res = orchestrator
        .structure_ocr_with_fallback(SAMPLE_OCR_RECIPE)
        .expect("available extraction");
    assert_eq!(res.engine_used, ExtractionEngine::AppleFm);
    assert_eq!(res.degraded_from_error, None);
    assert_eq!(res.doc.title, "Crema suave de calabaza con nata");

    // Verificar que Rust calculó los gramos exactos de "2 cdas de AOVE" (2 * 15 * 0.91 = 27.3 g)
    let aove = res
        .doc
        .ingredients
        .iter()
        .find(|i| i.canonical_food_id.as_deref() == Some("aove"))
        .expect("aove enriquecido");
    assert_eq!(aove.normalized_grams, Some(27.3));

    // Pulido de consejos con LLM local activo
    let tips_res = orchestrator
        .suggest_tips_with_fallback(&res.doc, Some(SubstitutionGoal::LowerFat))
        .expect("tips");
    assert!(tips_res.polished_by_local_llm);
    assert_eq!(tips_res.degraded_from_error, None);
    assert!(tips_res.tips[0].contains("leche evaporada"));

    // Organización de capítulos con LLM local activo
    let book_res = orchestrator
        .organize_chapters_with_fallback(
            "r1|Crema de calabaza|soup\nr2|Sopa de ajo|soup",
            "Invierno",
        )
        .expect("book");
    assert!(book_res.organized_by_local_llm);
    assert_eq!(book_res.outline.chapters[0].recipe_ids.len(), 2);
}

#[test]
fn state_battery_quota_exceeded_transparently_falls_back_without_losing_recipe() {
    let (catalog, subs) = test_catalog_and_subs();

    let sim = SimulatedOnDeviceAssistant::with_mode(SimulatedAiMode::available(
        LocalAiCapability::AndroidGeminiNano,
        Err(LocalAiError::BatteryQuotaExceeded),
        Err(LocalAiError::BatteryQuotaExceeded),
        Err(LocalAiError::BatteryQuotaExceeded),
    ));

    let orchestrator = LocalAiOrchestrator::new(sim, catalog, subs);
    let res = orchestrator
        .structure_ocr_with_fallback(SAMPLE_OCR_RECIPE)
        .expect("rescued by rust heuristic");

    assert_eq!(res.engine_used, ExtractionEngine::RustHeuristic);
    assert_eq!(
        res.degraded_from_error,
        Some(LocalAiError::BatteryQuotaExceeded)
    );
    assert_eq!(res.doc.validate(), Ok(()));
    assert_eq!(res.doc.category, DishCategory::Soup);
    assert_eq!(res.doc.ingredients.len(), 5);

    // Consejos de mejora también degradan limpiamente a tarjetas técnicas verificadas
    let tips_res = orchestrator
        .suggest_tips_with_fallback(&res.doc, Some(SubstitutionGoal::LowerFat))
        .expect("fallback tips");
    assert!(!tips_res.polished_by_local_llm);
    assert_eq!(
        tips_res.degraded_from_error,
        Some(LocalAiError::BatteryQuotaExceeded)
    );
    assert!(!tips_res.tips.is_empty());
    assert!(tips_res.tips[0].contains("grasa saturada"));

    // Capítulos del libro también degradan sin perder ningún ID
    let book_res = orchestrator
        .organize_chapters_with_fallback(
            "id_1|Croquetas|starter\nid_2|Bizcocho|dessert\nid_3|Lentejas|main",
            "Recetas de la abuela",
        )
        .expect("fallback book");
    assert!(!book_res.organized_by_local_llm);
    assert_eq!(
        book_res.degraded_from_error,
        Some(LocalAiError::BatteryQuotaExceeded)
    );
    book_res
        .outline
        .validate_against_ids(&["id_1".to_string(), "id_2".to_string(), "id_3".to_string()])
        .expect("all 3 ids preserved");
}

#[test]
fn state_context_window_exceeded_and_schema_validation_failed_always_recover() {
    let (catalog, subs) = test_catalog_and_subs();

    // 1. Texto OCR largo (> 2.500 caracteres) activa guarda proactiva de ventana de contexto
    let mut huge_ocr = SAMPLE_OCR_RECIPE.to_string();
    for step_idx in 3..55 {
        huge_ocr.push_str(&format!(
            "\n{step_idx}. Remover con paciencia y comprobar el punto de sal y textura cremosa del guiso familiar."
        ));
    }
    assert!(huge_ocr.chars().count() > 2_500);

    let sim_ctx = SimulatedOnDeviceAssistant::with_mode(SimulatedAiMode::available(
        LocalAiCapability::AndroidGeminiNano,
        Ok(sample_llm_structured_draft()),
        Err(LocalAiError::ContextWindowExceeded),
        Err(LocalAiError::ContextWindowExceeded),
    ));
    let orch_ctx = LocalAiOrchestrator::new(sim_ctx, Arc::clone(&catalog), Arc::clone(&subs));

    let res_huge = orch_ctx
        .structure_ocr_with_fallback(&huge_ocr)
        .expect("huge ocr parsed by heuristic-nlp");
    assert_eq!(res_huge.engine_used, ExtractionEngine::RustHeuristic);
    assert_eq!(
        res_huge.degraded_from_error,
        Some(LocalAiError::ContextWindowExceeded)
    );
    assert!(res_huge.doc.steps.len() >= 50);

    // 2. Más de 60 líneas en el índice del libro activa fallback proactivo sin perder ninguna de las 65 recetas
    let mut catalog_65 = String::new();
    let mut expected_65 = Vec::new();
    for i in 1..=65 {
        let id = format!("rec_{i}");
        expected_65.push(id.clone());
        catalog_65.push_str(&format!("{id}|Receta {i}|main\n"));
    }
    let book_65 = orch_ctx
        .organize_chapters_with_fallback(&catalog_65, "Gran Libro")
        .expect("65 recipes organized");
    assert!(!book_65.organized_by_local_llm);
    assert_eq!(
        book_65.degraded_from_error,
        Some(LocalAiError::ContextWindowExceeded)
    );
    book_65
        .outline
        .validate_against_ids(&expected_65)
        .expect("all 65 ids intact");

    // 3. Si el LLM local devuelve un documento inválido (ej. 0 raciones o pasos vacíos), cae a heuristic-nlp
    let mut broken_draft = sample_llm_structured_draft();
    broken_draft.servings_base = 0;

    let sim_bad_schema = SimulatedOnDeviceAssistant::with_mode(SimulatedAiMode::available(
        LocalAiCapability::AppleFoundationModels,
        Ok(broken_draft),
        Ok(vec![]),
        Ok(BookOutline {
            book_title_suggestion: None,
            chapters: vec![BookChapterPlan {
                title: "Incompleto".to_string(),
                subtitle: None,
                recipe_ids: vec!["solo_uno".to_string()], // falta el segundo id -> inválido
            }],
        }),
    ));
    let orch_bad = LocalAiOrchestrator::new(sim_bad_schema, catalog, subs);
    let rescued = orch_bad
        .structure_ocr_with_fallback(SAMPLE_OCR_RECIPE)
        .expect("rescued from invalid schema");
    assert_eq!(rescued.engine_used, ExtractionEngine::RustHeuristic);
    assert!(matches!(
        rescued.degraded_from_error,
        Some(LocalAiError::SchemaValidationFailed(_))
    ));

    let rescued_book = orch_bad
        .organize_chapters_with_fallback("solo_uno|A|main\nfalta_dos|B|dessert", "Casa")
        .expect("rescued book");
    assert!(!rescued_book.organized_by_local_llm);
    assert!(matches!(
        rescued_book.degraded_from_error,
        Some(LocalAiError::SchemaValidationFailed(_))
    ));
}

#[test]
fn state_unavailable_and_full_ocr_ai_security_pipeline_on_ubuntu_desktop() {
    let (catalog, subs) = test_catalog_and_subs();

    // 1. OCR espacial de dos columnas en escritorio
    let ocr_engine = DesktopOcrEngine::new();
    ocr_engine
        .set_mock_blocks(Some(vec![
            OcrRecognizedBlock {
                text: "Bizcocho rápido de pueblo (6 personas)".to_string(),
                x: 20.0,
                y: 20.0,
                width: 520.0,
                height: 25.0,
                confidence: 0.99,
            },
            OcrRecognizedBlock {
                text: "Preparación:\n1. Batir todo y hornear 25 min a 18OºC.".to_string(),
                x: 330.0,
                y: 75.0,
                width: 210.0,
                height: 50.0,
                confidence: 0.94,
            },
            OcrRecognizedBlock {
                text: "Ingredientes:\n- 3 huevos\n- 25Og de harina\n- 150 g de azúcar\n- 2 cdas de AOVE".to_string(),
                x: 20.0,
                y: 75.0,
                width: 210.0,
                height: 80.0,
                confidence: 0.96,
            },
        ]))
        .expect("inject blocks");

    let ocr_out = ocr_engine
        .recognize(&OcrImageRequest {
            image_base64: Some("dGVzdA==".to_string()),
            ..OcrImageRequest::default()
        })
        .expect("ocr ok");
    assert!(ocr_out.average_confidence > 0.95);

    // 2. Asistente en estado Unavailable (Linux/macOS/móvil antiguo) -> estructuración directa en Rust
    let desktop_assistant = DesktopUnavailableAssistant::default();
    assert!(!desktop_assistant.capability().is_available());

    let orchestrator = LocalAiOrchestrator::new(desktop_assistant, catalog, subs);
    let structured = orchestrator
        .structure_ocr_with_fallback(&ocr_out.reassembled_text)
        .expect("unavailable fallback");
    assert_eq!(structured.engine_used, ExtractionEngine::RustHeuristic);
    assert_eq!(structured.degraded_from_error, None);
    assert_eq!(structured.doc.category, DishCategory::Dessert);
    assert_eq!(structured.doc.steps[0].timer_seconds, Some(1500));
    assert_eq!(structured.doc.steps[0].temperature_celsius, Some(180));

    // 3. Seguridad biométrica y Modo Cocina (WakeLock en escritorio: no inhibe suspensión -> false)
    let security = DesktopSecurityEngine::new();
    let wl = security.set_wake_lock(true).expect("wake lock query");
    assert!(!wl.enabled);

    let prompt = BiometricPromptRequest::new("Bóveda Familiar", "Guardar clave de receta");
    security
        .vault_store_secret(&structured.doc.id, "ephemeral_share_key_256b", &prompt)
        .expect("vault store");

    security.set_biometric_approval(false).expect("deny bio");
    assert_eq!(
        security.vault_read_secret(&structured.doc.id, &prompt),
        Err(MobileSecurityError::BiometricRejected)
    );

    security.set_biometric_approval(true).expect("approve bio");
    assert_eq!(
        security
            .vault_read_secret(&structured.doc.id, &prompt)
            .expect("vault read"),
        Some("ephemeral_share_key_256b".to_string())
    );
}
