//! Repaso de recetas: cantidades sugeridas, pasos incompletos y avisos de lo que no cuadra.

use recetario_heuristic_nlp::{
    apply_suggestions, build_written_recipe, review_recipe, tidy_recipe, RecipeReview,
    SuggestionPlace, WrittenField, WrittenRecipe,
};
use recetario_nutrition::FoodCatalogIndex;
use seed_builder::default_food_catalog;

fn recipe(title: &str, servings: u8, ingredients: &str, steps: &str) -> WrittenRecipe {
    WrittenRecipe {
        title: title.to_string(),
        servings,
        ingredients: ingredients.to_string(),
        steps: steps.to_string(),
        note: String::new(),
    }
}

fn review(fields: &WrittenRecipe) -> RecipeReview {
    review_recipe(fields, &FoodCatalogIndex::new(default_food_catalog()))
}

fn suggested(fields: &WrittenRecipe, place: SuggestionPlace) -> Vec<String> {
    review(fields)
        .suggestions
        .into_iter()
        .filter(|s| s.place == place)
        .map(|s| s.after)
        .collect()
}

const LENTILS: &str = "lentejas\nchorizo\nzanahoria\ncebolla\najos\nlaurel\npimentón\naceite\nsal";
const LENTIL_STEPS: &str =
    "picas la cebolla y la zanahoria\nlo pones todo en la olla\nlo cueces a fuego lento";

#[test]
fn suggests_home_amounts_for_the_people_at_the_table() {
    let four = recipe("Lentejas de mamá", 4, LENTILS, LENTIL_STEPS);
    assert_eq!(
        suggested(&four, SuggestionPlace::Ingredients),
        [
            "300 g de lentejas",
            "160 g de chorizo",
            "2 zanahorias",
            "1 cebolla",
            "2 dientes de ajo",
            "1 hoja de laurel",
            "1 cucharadita de pimentón",
            "3 cucharadas de aceite",
            "Sal al gusto",
        ]
    );
    let ten = recipe(
        "Lentejas de mamá",
        10,
        "lentejas\ncebolla morada picada",
        LENTIL_STEPS,
    );
    assert_eq!(
        suggested(&ten, SuggestionPlace::Ingredients)[..2],
        ["800 g de lentejas", "3 cebollas moradas picadas"]
    );
}

#[test]
fn the_same_food_gets_another_amount_in_another_dish() {
    let pudding = recipe(
        "Arroz con leche",
        6,
        "arroz\nleche\nazúcar\ncáscara de limón",
        "Cueces el arroz con la leche y el limón 40 minutos\nAñades el azúcar",
    );
    assert_eq!(
        suggested(&pudding, SuggestionPlace::Ingredients),
        [
            "250 g de arroz",
            "1,5 litros de leche",
            "250 g de azúcar",
            "Cáscara de 1 limón"
        ]
    );
    let croquettes = recipe("Croquetas", 4, "harina\nleche", "Mezclas todo 10 minutos");
    assert_eq!(
        suggested(&croquettes, SuggestionPlace::Ingredients),
        ["80 g de harina", "800 ml de leche"]
    );
    let cake = recipe("Bizcocho", 8, "harina\nlevadura", "Mezclas todo");
    assert_eq!(
        suggested(&cake, SuggestionPlace::Ingredients),
        ["500 g de harina", "1 sobre de levadura"]
    );
}

#[test]
fn amounts_already_said_are_never_changed() {
    let said = recipe(
        "Guiso",
        4,
        "medio kilo de lentejas\nun puñado de almendras\nuna pizca de sal\naceite para freír\nunas hebras de azafrán\nperejil (opcional)",
        "Lo cueces todo 40 minutos",
    );
    assert_eq!(review(&said).suggestions, []);
}

#[test]
fn completes_steps_without_time_or_oven_temperature() {
    let stew = recipe("Lentejas", 4, "300 g de lentejas", LENTIL_STEPS);
    assert_eq!(
        suggested(&stew, SuggestionPlace::Steps),
        ["lo cueces a fuego lento durante unos 45 minutos."]
    );
    let cake = recipe(
        "Bizcocho",
        8,
        "500 g de harina",
        "Mezclas todo\nLo metes al horno",
    );
    assert_eq!(
        suggested(&cake, SuggestionPlace::Steps),
        ["Lo metes al horno a 180 grados durante unos 35 minutos."]
    );
    let by_eye = recipe(
        "Pisto",
        4,
        "1 cebolla",
        "Precalientas el horno a 200 grados\nPochas la cebolla hasta que esté blanda",
    );
    assert_eq!(suggested(&by_eye, SuggestionPlace::Steps), [""; 0]);
}

#[test]
fn finds_ingredients_named_only_in_the_steps_and_the_ones_never_used() {
    let fish = recipe(
        "Merluza",
        2,
        "350 g de merluza\n2 patatas\n80 ml de vino blanco",
        "Cueces las patatas 20 minutos\nAñades la merluza con el tomate",
    );
    let result = review(&fish);
    assert_eq!(result.suggestions.len(), 1);
    assert_eq!(result.suggestions[0].before, "");
    assert_eq!(result.suggestions[0].after, "2 tomates");
    assert!(result.suggestions[0].why.is_some());
    assert_eq!(
        result.advice,
        ["Los pasos no dicen cuándo se echa: vino blanco."]
    );
}

#[test]
fn warns_about_what_makes_no_sense() {
    let odd = recipe(
        "Garbanzos",
        4,
        "3 kg de sal\n10 g de garbanzos",
        "Servir\nCocer los garbanzos con sal 30 horas\nHornear a 400 grados 20 minutos\nlas bonitas del huerto de atrás",
    );
    let advice = review(&odd).advice.join("\n");
    for expected in [
        "«3 kg de sal» parece mucho para 4 personas",
        "«10 g de garbanzos» parece muy poco",
        "«Cocer los garbanzos con sal 30 horas» parece demasiado tiempo",
        "no suele pasar de 250 grados",
        "«Servir» va antes que",
        "¿Qué hay que hacer en «las bonitas del huerto de atrás»?",
    ] {
        assert!(
            advice.contains(expected),
            "falta «{expected}» en:\n{advice}"
        );
    }
    let salt_crust = recipe(
        "Dorada a la sal",
        2,
        "1 dorada\n2 kg de sal gorda",
        "Cubres la dorada con la sal\nHorneas 25 minutos a 200 grados",
    );
    assert_eq!(review(&salt_crust).advice, [""; 0]);
}

#[test]
fn complete_recipes_are_left_alone() {
    let complete = [
        recipe(
            "Lentejas estofadas",
            4,
            "320 g de lentejas pardinas\n1 cebolla\n2 zanahorias\n1 hoja de laurel\n2 cucharadas de aceite de oliva\n1 cucharadita de pimentón dulce\nSal al gusto",
            "Picar la cebolla y las zanahorias.\nSofreír la verdura en el aceite durante 10 minutos.\nAñadir las lentejas, el laurel y el pimentón.\nCubrir con agua y cocer 40 minutos a fuego suave.\nDejar reposar y servir.",
        ),
        recipe(
            "Tortilla de patatas",
            4,
            "800 g de patatas\n6 huevos\n1 cebolla\n300 ml de aceite de oliva\nSal al gusto",
            "Pela y corta las patatas en láminas.\nFríe las patatas y la cebolla a fuego medio 20 minutos.\nBate los huevos con una pizca de sal.\nMezcla las patatas con el huevo y deja reposar 5 minutos.\nCuaja la tortilla 3 minutos por cada lado.",
        ),
        recipe(
            "Pollo asado con limón",
            4,
            "1 pollo entero\n2 limones\n4 patatas\n1 vaso de vino blanco\n2 ramitas de tomillo\nSal y pimienta al gusto",
            "Precalentar el horno a 200 grados.\nPelar las patatas y ponerlas en la bandeja.\nFrotar el pollo con limón, sal, pimienta y tomillo.\nRegar con el vino y hornear 1 hora y 15 minutos.\nDejar reposar 10 minutos antes de trinchar.",
        ),
        recipe(
            "Gazpacho",
            6,
            "1 kg de tomates\n1 pimiento verde\n1 pepino\n1 diente de ajo\n50 ml de aceite de oliva\n2 cucharadas de vinagre\nSal al gusto",
            "Lavar y trocear las verduras.\nTriturar todo con el aceite, el vinagre y la sal.\nEnfriar en la nevera 2 horas.",
        ),
        recipe(
            "Bizcocho de yogur",
            8,
            "3 huevos\n1 yogur natural\n250 g de azúcar\n375 g de harina\n125 ml de aceite de girasol\n1 sobre de levadura química",
            "Se baten los huevos con el azúcar.\nSe añaden el yogur y el aceite.\nSe incorpora la harina con la levadura.\nSe hornea a 180 grados durante 35 minutos.",
        ),
        recipe(
            "Merluza en salsa verde",
            4,
            "4 lomos de merluza\n250 g de almejas\n2 dientes de ajo\n1 cucharada de harina\n200 ml de caldo de pescado\n1 manojo de perejil",
            "Doras el ajo en aceite.\nEchas la harina y el caldo y remueves.\nPones la merluza y las almejas y cueces 8 minutos.\nEspolvoreas el perejil y sirves.",
        ),
        recipe(
            "Arroz con leche",
            6,
            "200 g de arroz\n1,5 litros de leche entera\n150 g de azúcar\n1 rama de canela\nPiel de 1 limón",
            "Hervir la leche con la canela y la piel de limón.\nAñadir el arroz y cocer 45 minutos sin dejar de remover.\nEchar el azúcar y cocer 5 minutos más.\nDejar enfriar.",
        ),
    ];
    for fields in &complete {
        let result = review(fields);
        let missing_oil = fields.title.starts_with("Merluza");
        assert_eq!(
            result.suggestions.len(),
            usize::from(missing_oil),
            "{}: {:?}",
            fields.title,
            result.suggestions
        );
        assert_eq!(result.advice, [""; 0], "{}", fields.title);
        assert!(!result.untidy, "{}: {:?}", fields.title, result.tidy);
    }
}

#[test]
fn accepting_everything_leaves_nothing_to_suggest_and_a_recipe_that_can_be_saved() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    for fields in [
        recipe("lentejas", 4, LENTILS, LENTIL_STEPS),
        recipe(
            "Croquetas",
            4,
            "harina\nleche\nmantequilla\njamón\nhuevo\npan rallado\nsal",
            "Haces la bechamel con todo\nFríes en aceite",
        ),
        recipe(
            "Merluza al horno",
            2,
            "merluza\npatatas\nazafrán\nsal y pimienta\nperejil\nlimón",
            "Asas las patatas\nAñades la merluza y horneas con el tomate",
        ),
    ] {
        let tidy = tidy_recipe(&fields);
        let once = apply_suggestions(&tidy, &review(&tidy).suggestions);
        let again = review(&once);
        assert_eq!(again.suggestions, [], "{}", fields.title);
        assert!(!again.untidy, "{:?}", again.tidy);
        let doc = build_written_recipe(&once, None, &catalog).expect("receta");
        // «Sal y pimienta al gusto» son dos ingredientes en una línea.
        assert!(doc.ingredients.len() >= once.ingredients.lines().count());
    }
}

#[test]
fn a_suggestion_for_a_line_that_changed_is_ignored() {
    let fields = recipe("Lentejas", 4, "lentejas", "Cocer 40 minutos");
    let suggestions = review(&fields).suggestions;
    let mut changed = fields;
    changed.ingredients = "1 kg de lentejas".to_string();
    assert_eq!(apply_suggestions(&changed, &suggestions), changed);
}

#[test]
fn tidies_the_text_without_changing_what_it_says() {
    let messy = recipe(
        "  lentejas   de mamá. ",
        4,
        "- 2 huevos\n• sal\nsal\n\n250 g  de harina,",
        "1. cocer 1.5 horas\n2) remover\n\nremover\n- servir",
    );
    let tidy = tidy_recipe(&messy);
    assert_eq!(tidy.title, "Lentejas de mamá");
    assert_eq!(tidy.ingredients, "2 huevos\nSal\n250 g de harina");
    assert_eq!(tidy.steps, "Cocer 1.5 horas.\nRemover.\nServir.");
    assert_eq!(tidy_recipe(&tidy), tidy);

    let long = recipe(
        "X",
        4,
        "",
        "Picas la cebolla y la zanahoria en trozos pequeños. Luego las pochas a fuego lento con el aceite. Cuando estén blandas echas las lentejas y el laurel.",
    );
    assert_eq!(tidy_recipe(&long).steps.lines().count(), 3);
}

#[test]
fn unknown_cooking_time_is_not_invented() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let build = |steps: &str| {
        let fields = recipe("Lentejas", 4, "300 g de lentejas\n1 chorizo", steps);
        build_written_recipe(&fields, None, &catalog).expect("receta válida")
    };
    assert_eq!(build("Cocer todo").total_minutes(), 0);
    assert_eq!(build("Cocer todo 45 minutos").total_minutes(), 50);

    // Guardada por una versión anterior, con la preparación calculada por el número de líneas.
    let mut old = build("Cocer todo");
    old.prep_minutes = 5;
    assert_eq!(old.total_minutes(), 0);
    // Y una ensalada con su tiempo escrito se respeta.
    old.prep_minutes = 15;
    assert_eq!(old.total_minutes(), 15);
}

#[test]
fn names_the_required_fields_left_blank() {
    let blank = review(&recipe("Lentejas", 4, "   ", " \n "));
    assert_eq!(
        blank.blank,
        [WrittenField::Ingredients, WrittenField::Steps]
    );
    assert!(review(&recipe("Lentejas", 4, LENTILS, LENTIL_STEPS))
        .blank
        .is_empty());
}
