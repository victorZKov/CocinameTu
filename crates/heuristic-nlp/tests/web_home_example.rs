//! La portada de cocinametu.es (`SpokenRecipe.svelte`) enseña una receta dictada y lo que queda
//! escrito. Esta prueba asegura que la aplicación escribe eso mismo.

use recetario_domain::DictationSection;
use recetario_heuristic_nlp::{apply_suggestions, review_recipe, tidy_dictation, WrittenRecipe};
use recetario_nutrition::FoodCatalogIndex;
use seed_builder::default_food_catalog;

const PAGE: &str = include_str!("../../../apps/web-pwa/src/components/SpokenRecipe.svelte");
const INGREDIENTS: &str =
    "Pues lleva lentejas, un chorizo, dos zanahorias, una cebolla y una hoja de laurel, para cuatro.";
const STEPS: &str =
    "Picas la cebolla y la zanahoria, lo pones todo en la olla con agua y lo cueces a fuego lento.";

#[test]
fn the_home_page_shows_what_the_app_writes() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let ingredients = tidy_dictation(DictationSection::Ingredients, INGREDIENTS, &catalog);
    assert_eq!(ingredients.servings, Some(4));
    let heard = WrittenRecipe {
        title: "Lentejas de mamá".to_string(),
        servings: 4,
        ingredients: ingredients.text,
        steps: tidy_dictation(DictationSection::Steps, STEPS, &catalog).text,
        note: String::new(),
    };
    let tidy = review_recipe(&heard, &catalog).tidy;
    let written = apply_suggestions(&tidy, &review_recipe(&tidy, &catalog).suggestions);

    assert_eq!(
        written.ingredients,
        "300 g de lentejas\n1 chorizo\n2 zanahorias\n1 cebolla\n1 hoja de laurel"
    );
    assert_eq!(
        written.steps,
        "Picas la cebolla y la zanahoria.\nLo pones todo en la olla con agua y lo cueces a fuego lento durante unos 45 minutos."
    );

    let shown = PAGE
        .replace("<span class=\"mark\">", "")
        .replace("</span>", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(shown.contains(&format!("{INGREDIENTS} {STEPS}")));
    for line in written.ingredients.lines().chain(written.steps.lines()) {
        assert!(shown.contains(line), "la portada no enseña «{line}»");
    }
}
