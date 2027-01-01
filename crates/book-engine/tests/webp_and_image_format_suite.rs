use recetario_book_engine::{
    compile_book_pdfs, BindingType, BookPhotoAsset, BookProjectSpec, BookTemplateStyle,
    CuratableRecipe, PhotoLayoutMode, TrimSize,
};
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    StepItem,
};

/// WebP sin pérdida de 1×1 píxel.
const WEBP_1X1: &[u8] = &[
    0x52, 0x49, 0x46, 0x46, 0x1A, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x4C,
    0x0D, 0x00, 0x00, 0x00, 0x2F, 0x00, 0x00, 0x00, 0x10, 0x07, 0x10, 0x11, 0x11, 0x88, 0x88, 0xFE,
    0x07, 0x00,
];

/// PNG 1×1 blanco válido.
const TINY_VALID_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xFF, 0xFF, 0x3F,
    0x00, 0x05, 0xFE, 0x02, 0xFE, 0xDC, 0xCC, 0x59, 0xE7, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn sample_recipe(title: &str) -> RecipeDocV1 {
    RecipeDocV1 {
        schema_version: 1,
        id: new_uuid_v7(),
        title: title.to_string(),
        author_note: None,
        servings_base: 4,
        prep_minutes: 10,
        cook_minutes: 20,
        difficulty: Difficulty::Easy,
        category: DishCategory::Main,
        flavors: FlavorProfile::default(),
        ingredients: vec![IngredientItem {
            id: new_uuid_v7(),
            display_text: "4 huevos".to_string(),
            canonical_food_id: None,
            quantity_value: None,
            quantity_unit: None,
            normalized_grams: None,
            scaling_mode: ScalingMode::Linear,
            optional: false,
        }],
        steps: vec![StepItem {
            step_number: 1,
            instruction: "Mezclar todo.".to_string(),
            timer_seconds: None,
            temperature_celsius: None,
        }],
    }
}

fn default_project() -> BookProjectSpec {
    BookProjectSpec {
        title: "Recetario".to_string(),
        subtitle: None,
        dedication: None,
        trim_size: TrimSize::Editorial170x240,
        binding_type: BindingType::Hardcover,
        paper_ppi: 400,
        template_style: BookTemplateStyle::ClassicFamily,
        custom_outline: None,
    }
}

#[test]
fn webp_cover_photo_does_not_break_the_book() {
    let doc = sample_recipe("Tortilla de patatas");
    let mut receta = CuratableRecipe::from_doc(doc.clone());
    receta.cover_photo = Some(BookPhotoAsset {
        media_id: "foto1".to_string(),
        recipe_id: doc.id,
        width_px: 2400,
        height_px: 1600,
        image_bytes: Some(WEBP_1X1.to_vec()),
        format_ext: "webp".to_string(),
    });
    let proyecto = default_project();
    let resultado = compile_book_pdfs(&proyecto, &[receta], None);
    assert!(
        resultado.is_ok(),
        "{:?}",
        resultado.err().map(|e| e.to_string())
    );
    let bundle = resultado.expect("bundle");
    assert!(bundle.interior_pdf.starts_with(b"%PDF-1."));
    assert!(bundle.cover_pdf.starts_with(b"%PDF-1."));
    assert!(bundle.dpi_report.all_pass_threshold);

    // Incluso si `format_ext` miente ("png" con bytes WebP o "webp" con bytes PNG), manda la cabecera
    let doc2 = sample_recipe("Gazpacho andaluz");
    let mut receta2 = CuratableRecipe::from_doc(doc2.clone());
    receta2.cover_photo = Some(BookPhotoAsset {
        media_id: "foto2".to_string(),
        recipe_id: doc2.id,
        width_px: 2400,
        height_px: 1600,
        image_bytes: Some(TINY_VALID_PNG.to_vec()),
        format_ext: "webp".to_string(),
    });
    let resultado2 = compile_book_pdfs(&proyecto, &[receta2], None);
    assert!(resultado2.is_ok());
}

#[test]
fn unknown_image_format_is_reported_not_fatal() {
    let doc_unknown = sample_recipe("Sopa de ajo castellana");
    let mut receta_unknown = CuratableRecipe::from_doc(doc_unknown.clone());
    receta_unknown.cover_photo = Some(BookPhotoAsset {
        media_id: "foto_corrupta".to_string(),
        recipe_id: doc_unknown.id,
        width_px: 2400,
        height_px: 1600,
        image_bytes: Some(b"esto no es una imagen valida".to_vec()),
        format_ext: "png".to_string(),
    });

    let doc_bad_webp = sample_recipe("Arroz al horno");
    let mut receta_bad_webp = CuratableRecipe::from_doc(doc_bad_webp.clone());
    receta_bad_webp.cover_photo = Some(BookPhotoAsset {
        media_id: "foto_webp_roto".to_string(),
        recipe_id: doc_bad_webp.id,
        width_px: 2400,
        height_px: 1600,
        image_bytes: Some(b"RIFF\x10\x00\x00\x00WEBPVP8 corrupted".to_vec()),
        format_ext: "webp".to_string(),
    });

    let bundle = compile_book_pdfs(&default_project(), &[receta_unknown, receta_bad_webp], None)
        .expect("compilacion no debe fallar ante imagenes invalidas");

    assert!(bundle.interior_pdf.starts_with(b"%PDF-1."));
    assert!(!bundle.dpi_report.all_pass_threshold);
    assert_eq!(bundle.dpi_report.warnings.len(), 2);

    let warn_unknown = bundle
        .dpi_report
        .warnings
        .iter()
        .find(|w| w.recipe_title == "Sopa de ajo castellana")
        .expect("aviso para Sopa de ajo castellana");
    assert_eq!(warn_unknown.applied_layout, PhotoLayoutMode::NoPhoto);
    assert!(warn_unknown.message_es.contains("Sopa de ajo castellana"));

    let warn_bad_webp = bundle
        .dpi_report
        .warnings
        .iter()
        .find(|w| w.recipe_title == "Arroz al horno")
        .expect("aviso para Arroz al horno");
    assert_eq!(warn_bad_webp.applied_layout, PhotoLayoutMode::NoPhoto);
    assert!(warn_bad_webp.message_es.contains("Arroz al horno"));
}
