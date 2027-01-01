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

fn base_busqueda_con_embeddings() -> (Database, recetario_local_embed::LocalEmbedder) {
    use recetario_local_embed::{LocalEmbedder, TextEmbedder};
    let embedder = LocalEmbedder::deterministic_offline().expect("embedder");
    let mut db = Database::open_in_memory().expect("db");
    for (titulo, ingredientes, total_cook, gf) in [
        (
            "Tarta sin azúcar",
            vec!["200 g de harina", "3 huevos", "100 g de mantequilla"],
            35_u16,
            false,
        ),
        (
            "Ensalada de tomate",
            vec!["2 tomates", "1 cebolla", "1 chorrito de aceite"],
            5_u16,
            true,
        ),
        (
            "Salmón a la plancha",
            vec!["400 g de salmón", "1 limón"],
            12_u16,
            true,
        ),
        (
            "Pollo en salsa",
            vec!["1 pollo troceado", "1 cebolla", "200 ml de nata"],
            25_u16,
            true,
        ),
        (
            "Lentejas estofadas",
            vec!["300 g de lentejas", "1 zanahoria", "1 pizca de sal"],
            45_u16,
            true,
        ),
    ] {
        let mut doc = receta(titulo, &ingredientes);
        doc.prep_minutes = 5;
        doc.cook_minutes = total_cook.saturating_sub(5);
        let vec = embedder.embed_recipe(&doc).expect("embed");
        let mut input = SaveRecipeInput::from_doc(doc);
        if gf {
            input.dietary_flags = vec!["gluten_free".to_string()];
        }
        db.save_recipe_with_embedding(&input, &vec).expect("save");
    }
    (db, embedder)
}

#[test]
fn query_without_matches_returns_nothing() {
    let db = base_busqueda();
    let hits = titulos(&db, "xyzzy qwerty");
    assert!(hits.is_empty(), "{hits:?}");
}

#[test]
fn query_without_matches_returns_nothing_with_embedding() {
    use recetario_local_embed::TextEmbedder;
    let (db, embedder) = base_busqueda_con_embeddings();
    let q_vec = embedder.embed_query("xyzzy qwerty").expect("embed query");
    let (_, hits) = db
        .search_recipes_hybrid_rrf("xyzzy qwerty", Some(&q_vec), 30)
        .expect("búsqueda");
    assert!(hits.is_empty(), "{hits:?}");
}

#[test]
fn filter_only_queries_and_lentejas_behave_as_expected() {
    use recetario_local_embed::TextEmbedder;
    let (db, embedder) = base_busqueda_con_embeddings();

    // Consultas que solo contienen filtros: deben listar todas las recetas que los cumplen (con y sin embedding)
    for consulta in ["rápido", "sin gluten"] {
        let (_, hits_no_vec) = db
            .search_recipes_hybrid_rrf(consulta, None, 30)
            .expect("sin vector");
        let q_vec = embedder.embed_query(consulta).expect("embed");
        let (_, hits_vec) = db
            .search_recipes_hybrid_rrf(consulta, Some(&q_vec), 30)
            .expect("con vector");
        assert!(
            !hits_no_vec.is_empty(),
            "esperados resultados para {consulta:?}"
        );
        assert_eq!(
            hits_no_vec.len(),
            hits_vec.len(),
            "mismos resultados con y sin vector para consulta solo-filtros {consulta:?}"
        );
    }

    // "sin gluten" excluye Tarta sin azúcar (lleva harina) y devuelve las 4 restantes
    let (_, gf_hits) = db
        .search_recipes_hybrid_rrf("sin gluten", None, 30)
        .expect("sin gluten");
    assert_eq!(gf_hits.len(), 4);
    assert!(!gf_hits.iter().any(|h| h.title == "Tarta sin azúcar"));

    // "lentejas" devuelve "Lentejas estofadas" en primer lugar
    let q_lentejas = embedder.embed_query("lentejas").expect("embed lentejas");
    let (_, lentejas_hits) = db
        .search_recipes_hybrid_rrf("lentejas", Some(&q_lentejas), 30)
        .expect("lentejas");
    assert_eq!(
        lentejas_hits.first().map(|h| h.title.as_str()),
        Some("Lentejas estofadas")
    );
}
