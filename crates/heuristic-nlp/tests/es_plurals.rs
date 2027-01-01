use recetario_heuristic_nlp::parse_ingredient_line;
use recetario_nutrition::FoodCatalogIndex;
use seed_builder::default_food_catalog;

fn alimento(linea: &str) -> Option<String> {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    parse_ingredient_line(linea, &catalog)
        .expect("ingrediente")
        .remove(0)
        .canonical_food_id
}

#[test]
fn plurals_in_es_resolve() {
    assert_eq!(alimento("2 coliflores").as_deref(), Some("coliflor"));
    assert_eq!(alimento("3 panes").as_deref(), Some("pan"));
    assert_eq!(alimento("2 tomates").as_deref(), Some("tomate"));
    assert_eq!(alimento("2 calabacines").as_deref(), Some("calabacin"));
    assert_eq!(alimento("2 limones").as_deref(), Some("limon"));
    assert_eq!(alimento("100 g de nueces").as_deref(), Some("nueces"));
}
