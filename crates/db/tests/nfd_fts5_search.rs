use recetario_db::{Database, SaveRecipeInput};
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    StepItem,
};

fn nfd_doc(title: &str, ingredients: &[&str]) -> RecipeDocV1 {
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
        ingredients: ingredients
            .iter()
            .map(|text| IngredientItem {
                id: new_uuid_v7(),
                display_text: (*text).to_string(),
                canonical_food_id: None,
                quantity_value: None,
                quantity_unit: None,
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            })
            .collect(),
        steps: vec![StepItem {
            step_number: 1,
            instruction: "Mezclar todo.".to_string(),
            timer_seconds: None,
            temperature_celsius: None,
        }],
    }
}

#[test]
fn fts5_indexes_and_matches_nfd_text_identically_to_nfc() {
    let mut db = Database::open_in_memory().expect("in-memory db");
    let doc = nfd_doc(
        "Albo\u{301}ndigas con pimento\u{301}n",
        &["1 pizca de azafra\u{301}n", "1 can\u{303}a de apio"],
    );
    db.save_recipe(&SaveRecipeInput::from_doc(doc))
        .expect("save nfd doc");

    let hits_plain = db
        .search_recipes_fts("albondigas pimenton", 10)
        .expect("fts plain query");
    assert_eq!(hits_plain.len(), 1);

    let hits_nfc = db
        .search_recipes_fts("albóndigas azafrán", 10)
        .expect("fts nfc query");
    assert_eq!(hits_nfc.len(), 1);

    let hits_nfd = db
        .search_recipes_fts("albo\u{301}ndigas can\u{303}a", 10)
        .expect("fts nfd query");
    assert_eq!(hits_nfd.len(), 1);
}
