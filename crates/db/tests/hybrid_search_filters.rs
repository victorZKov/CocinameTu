use recetario_db::{Database, SaveRecipeInput};
use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
    StepItem,
};

fn receta(titulo: &str, ingredientes: &[&str]) -> RecipeDocV1 {
    RecipeDocV1 {
        schema_version: 1,
        id: new_uuid_v7(),
        title: titulo.to_string(),
        author_note: None,
        servings_base: 4,
        prep_minutes: 10,
        cook_minutes: 20,
        difficulty: Difficulty::Easy,
        category: DishCategory::Main,
        flavors: FlavorProfile::default(),
        ingredients: ingredientes
            .iter()
            .map(|texto| IngredientItem {
                id: new_uuid_v7(),
                display_text: (*texto).to_string(),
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

fn base_busqueda() -> Database {
    let mut db = Database::open_in_memory().expect("db");
    for (titulo, ingredientes) in [
        (
            "Tarta sin azúcar",
            vec!["200 g de harina", "3 huevos", "100 g de mantequilla"],
        ),
        (
            "Ensalada de tomate",
            vec!["2 tomates", "1 cebolla", "1 chorrito de aceite"],
        ),
        ("Salmón a la plancha", vec!["400 g de salmón", "1 limón"]),
        (
            "Pollo en salsa",
            vec!["1 pollo troceado", "1 cebolla", "200 ml de nata"],
        ),
        (
            "Lentejas estofadas",
            vec!["300 g de lentejas", "1 zanahoria", "1 pizca de sal"],
        ),
    ] {
        db.save_recipe(&SaveRecipeInput::from_doc(receta(titulo, &ingredientes)))
            .expect("guardar");
    }
    db
}

fn titulos(db: &Database, consulta: &str) -> Vec<String> {
    let (_, hits) = db
        .search_recipes_hybrid_rrf(consulta, None, 30)
        .expect("búsqueda");
    hits.into_iter().map(|h| h.title).collect()
}

#[test]
fn sin_term_matches_whole_words_in_ingredients_only() {
    let db = base_busqueda();
    let ensalada_sin_sal = titulos(&db, "ensalada sin sal");
    assert!(ensalada_sin_sal.contains(&"Ensalada de tomate".to_string()));
    assert!(!ensalada_sin_sal.contains(&"Lentejas estofadas".to_string()));

    assert!(titulos(&db, "salmon sin sal").contains(&"Salmón a la plancha".to_string()));
    assert!(titulos(&db, "pollo en salsa sin sal").contains(&"Pollo en salsa".to_string()));

    assert!(titulos(&db, "tarta sin azucar").contains(&"Tarta sin azúcar".to_string()));
    assert!(!titulos(&db, "pollo sin nata").contains(&"Pollo en salsa".to_string()));
}
