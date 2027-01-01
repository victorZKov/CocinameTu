use recetario_heuristic_nlp::parse_ocr_recipe;
use recetario_nutrition::{
    convert_to_grams, FoodCatalogIndex, MAX_GRAMS_PER_DIENTE, MAX_GRAMS_PER_HOJA,
    MAX_GRAMS_PER_LONCHA, MAX_GRAMS_PER_RAMA, MAX_GRAMS_PER_REBANADA, MAX_GRAMS_PER_SOBRE,
};
use seed_builder::default_food_catalog;

#[test]
fn leaf_units_do_not_use_whole_piece_weight() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let doc = parse_ocr_recipe(
        "Ensalada verde\nIngredientes:\n- 4 hojas de lechuga\n- 2 hojas de laurel\n- 2 dientes de ajo\nPreparación:\n1. Mezclar todo.",
        &catalog,
    )
    .expect("receta");
    let gramos: Vec<Option<f64>> = doc.ingredients.iter().map(|i| i.normalized_grams).collect();
    let lechuga = gramos[0].expect("gramos de lechuga");
    assert!(
        (20.0..=60.0).contains(&lechuga),
        "4 hojas de lechuga = {lechuga} g"
    );
    assert_eq!(gramos[1], Some(1.0));
    assert_eq!(gramos[2], Some(10.0));
}

#[test]
fn loaf_slices_and_preserved_unit_weights() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let doc = parse_ocr_recipe(
        "Tostadas y guiso\nIngredientes:\n- 1 barra de pan\n- 2 rebanadas de pan\n- 1 sobre de azafrán\n- 1 lata de tomate triturado\nPreparación:\n1. Servir.",
        &catalog,
    )
    .expect("receta");
    let grams: Vec<Option<f64>> = doc.ingredients.iter().map(|i| i.normalized_grams).collect();
    let loaf = grams[0].expect("barra de pan");
    assert!((200.0..=300.0).contains(&loaf), "1 barra de pan = {loaf} g");
    assert_eq!(grams[1], Some(60.0));
    assert_eq!(grams[2], Some(0.2));
    assert_eq!(grams[3], Some(400.0));
}

#[test]
fn piece_units_stay_below_per_unit_cap_for_whole_catalog() {
    let catalog = default_food_catalog();
    let caps = [
        ("diente", MAX_GRAMS_PER_DIENTE),
        ("sobre", MAX_GRAMS_PER_SOBRE),
        ("hoja", MAX_GRAMS_PER_HOJA),
        ("rama", MAX_GRAMS_PER_RAMA),
        ("rebanada", MAX_GRAMS_PER_REBANADA),
        ("loncha", MAX_GRAMS_PER_LONCHA),
    ];

    for entry in &catalog {
        for (unit, cap) in caps {
            let grams = convert_to_grams(1.0, Some(unit), Some(entry)).expect("convert ok");
            assert!(
                grams <= cap,
                "1 {unit} de '{}' dio {grams} g > máximo {cap} g",
                entry.food_id
            );
        }
    }
}
