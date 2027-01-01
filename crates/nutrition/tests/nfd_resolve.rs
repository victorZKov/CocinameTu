use recetario_nutrition::FoodCatalogIndex;
use seed_builder::default_food_catalog;

#[test]
fn resolve_food_treats_nfd_identically_to_nfc() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let nfc = catalog.resolve_food("pimentón dulce");
    let nfd = catalog.resolve_food("pimento\u{301}n dulce");

    assert!(nfc.is_some(), "expected 'pimentón dulce' in catalog");
    assert_eq!(
        nfd.map(|e| &e.food_id),
        nfc.map(|e| &e.food_id),
        "NFD input should resolve to the exact same food as NFC"
    );
}
