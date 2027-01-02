use recetario_book_engine::{
    compile_book_pdfs, BookPhotoAsset, BookProjectSpec, BookTemplateStyle, CuratableRecipe,
};
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    StepItem, RECIPE_SCHEMA_VERSION_V1,
};

fn recipe(title: &str) -> CuratableRecipe {
    CuratableRecipe {
        doc: RecipeDocV1 {
            schema_version: RECIPE_SCHEMA_VERSION_V1,
            id: new_uuid_v7(),
            title: title.to_string(),
            author_note: None,
            servings_base: 4,
            prep_minutes: 10,
            cook_minutes: 15,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile::default(),
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                canonical_food_id: None,
                display_text: "2 huevos".to_string(),
                quantity_value: Some(2.0),
                quantity_unit: None,
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Batir y cuajar.".to_string(),
                timer_seconds: Some(300),
                temperature_celsius: None,
            }],
        },
        family_rating: None,
        times_cooked: 0,
        family_author: None,
        cover_photo: None,
    }
}

/// PNG de 1x1 píxeles.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xFF, 0xFF, 0x3F,
    0x00, 0x05, 0xFE, 0x02, 0xFE, 0xDC, 0xCC, 0x59, 0xE7, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn recipe_with_photo(title: &str) -> CuratableRecipe {
    let mut recipe = recipe(title);
    recipe.cover_photo = Some(BookPhotoAsset {
        media_id: "foto".to_string(),
        recipe_id: recipe.doc.id.clone(),
        width_px: 2200,
        height_px: 900,
        image_bytes: Some(TINY_PNG.to_vec()),
        format_ext: "png".to_string(),
    });
    recipe
}

fn contains(pdf: &[u8], needle: &str) -> bool {
    pdf.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn assert_tagged(pdf: &[u8]) {
    assert!(contains(pdf, "/StructTreeRoot"));
    assert!(contains(pdf, "/Lang(es)"));
    assert!(contains(pdf, "<dc:title>"));
}

#[test]
fn the_three_templates_export_tagged_pdfs() {
    for template_style in [
        BookTemplateStyle::ClassicFamily,
        BookTemplateStyle::ModernBento,
        BookTemplateStyle::KitchenCoil,
    ] {
        let project = BookProjectSpec {
            template_style,
            ..BookProjectSpec::default()
        };
        // El emoji no tiene glifo y PDF/UA-1 lo rechaza: el libro tiene que salir igual.
        for title in ["Tortilla", "Tortilla \u{1F373}"] {
            let bundle =
                compile_book_pdfs(&project, &[recipe(title)], None).expect("compile tagged book");
            assert_tagged(&bundle.interior_pdf);
            assert_tagged(&bundle.cover_pdf);
        }
        // Con datos corrientes la exportación PDF/UA-1 tiene que pasar sin recurrir a la otra.
        let bundle = compile_book_pdfs(&project, &[recipe_with_photo("Tortilla")], None)
            .expect("compile book with photo");
        assert!(contains(&bundle.interior_pdf, "pdfuaid"));
        assert!(contains(&bundle.cover_pdf, "pdfuaid"));
        if template_style == BookTemplateStyle::ClassicFamily {
            assert!(contains(&bundle.interior_pdf, "Foto de Tortilla"));
        }
    }
}
