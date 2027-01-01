use recetario_heuristic_nlp::parse_ocr_recipe;
use recetario_nutrition::{analyze_recipe_nutrition, FoodCatalogIndex};
use seed_builder::default_food_catalog;

#[test]
fn peanut_butter_declares_peanut_allergen() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let doc = parse_ocr_recipe(
        "Tostadas con crema de cacahuete\nIngredientes:\n- 2 cucharadas de mantequilla de cacahuete\n- 2 rebanadas de pan\nPreparación:\n1. Untar el pan.",
        &catalog,
    )
    .expect("receta");
    let report = analyze_recipe_nutrition(&doc, &catalog).expect("análisis");
    assert!(
        report.allergens.iter().any(|a| a == "peanuts"),
        "alérgenos: {:?}",
        report.allergens
    );
    assert!(
        !report.allergens.iter().any(|a| a == "milk"),
        "alérgenos: {:?}",
        report.allergens
    );
}

#[test]
fn coconut_milk_is_not_dairy() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let doc = parse_ocr_recipe(
        "Curry de verduras\nIngredientes:\n- 200 ml de leche de coco\n- 2 zanahorias\nPreparación:\n1. Cocer todo 20 minutos.",
        &catalog,
    )
    .expect("receta");
    let report = analyze_recipe_nutrition(&doc, &catalog).expect("análisis");
    assert!(
        !report.allergens.iter().any(|a| a == "milk"),
        "alérgenos: {:?}",
        report.allergens
    );
    assert!(
        report.dietary_flags.iter().any(|f| f == "lactose_free"),
        "banderas: {:?}",
        report.dietary_flags
    );
}

#[test]
fn almond_flour_almond_milk_and_soy_sauce_allergens() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());

    let almond_flour_doc = parse_ocr_recipe(
        "Bizcocho de almendra\nIngredientes:\n- 150 g de harina de almendra\n- 3 huevos\nPreparación:\n1. Mezclar y hornear 30 minutos.",
        &catalog,
    )
    .expect("receta harina de almendra");
    let almond_flour_report =
        analyze_recipe_nutrition(&almond_flour_doc, &catalog).expect("análisis harina almendra");
    assert!(
        almond_flour_report.allergens.iter().any(|a| a == "nuts"),
        "alérgenos harina de almendra: {:?}",
        almond_flour_report.allergens
    );
    assert!(
        !almond_flour_report.allergens.iter().any(|a| a == "gluten"),
        "harina de almendra no debe declarar gluten: {:?}",
        almond_flour_report.allergens
    );

    let almond_milk_doc = parse_ocr_recipe(
        "Porridge de frutas\nIngredientes:\n- 200 ml de leche de almendra\n- 1 platano\nPreparación:\n1. Calentar 5 minutos.",
        &catalog,
    )
    .expect("receta leche de almendra");
    let almond_milk_report =
        analyze_recipe_nutrition(&almond_milk_doc, &catalog).expect("análisis leche almendra");
    assert!(
        almond_milk_report.allergens.iter().any(|a| a == "nuts"),
        "alérgenos leche de almendra: {:?}",
        almond_milk_report.allergens
    );
    assert!(
        !almond_milk_report.allergens.iter().any(|a| a == "milk"),
        "leche de almendra no es lácteo: {:?}",
        almond_milk_report.allergens
    );
    assert!(
        almond_milk_report
            .dietary_flags
            .iter()
            .any(|f| f == "lactose_free"),
        "banderas leche de almendra: {:?}",
        almond_milk_report.dietary_flags
    );

    let soy_doc = parse_ocr_recipe(
        "Verduras salteadas\nIngredientes:\n- 2 cucharadas de salsa de soja\n- 2 zanahorias\nPreparación:\n1. Saltear 5 minutos.",
        &catalog,
    )
    .expect("receta salsa de soja");
    let soy_report = analyze_recipe_nutrition(&soy_doc, &catalog).expect("análisis salsa soja");
    assert!(
        soy_report.allergens.iter().any(|a| a == "soy"),
        "alérgenos salsa de soja: {:?}",
        soy_report.allergens
    );
    assert!(
        soy_report.allergens.iter().any(|a| a == "gluten"),
        "salsa de soja tradicional contiene gluten: {:?}",
        soy_report.allergens
    );
}
