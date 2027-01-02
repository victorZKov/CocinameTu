use recetario_book_engine::{
    compile_book_pdfs, BookProjectSpec, BookTemplateStyle, CuratableRecipe,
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
    }
}
