//! Recetas caseras dictadas en español, tal como las entrega un reconocedor de voz: sin puntuación
//! en la mayoría de los casos, con muletillas, correcciones y números dichos con palabras.

use recetario_domain::{DictationReviewField, DictationSection};
use recetario_heuristic_nlp::{
    arrange_dictation, build_written_recipe, review_marks, tidy_dictation, TidyDictation,
};
use recetario_nutrition::FoodCatalogIndex;
use seed_builder::default_food_catalog;

fn catalog() -> FoodCatalogIndex {
    FoodCatalogIndex::new(default_food_catalog())
}

fn ingredients(text: &str) -> TidyDictation {
    tidy_dictation(DictationSection::Ingredients, text, &catalog())
}

fn ingredient_lines(text: &str) -> Vec<String> {
    ingredients(text).text.lines().map(str::to_string).collect()
}

fn steps(text: &str) -> Vec<String> {
    tidy_dictation(DictationSection::Steps, text, &catalog())
        .text
        .lines()
        .map(str::to_string)
        .collect()
}

fn title(text: &str) -> String {
    tidy_dictation(DictationSection::Title, text, &catalog()).text
}

// --- Guiadas: ingredientes ---

#[test]
fn lentils_without_punctuation() {
    let tidy = ingredients(
        "pues mira lleva trescientos gramos de lentejas dos zanahorias una cebolla y un chorizo para cuatro personas",
    );
    assert_eq!(tidy.servings, Some(4));
    assert_eq!(
        tidy.text.lines().collect::<Vec<_>>(),
        [
            "300 gramos de lentejas",
            "2 zanahorias",
            "1 cebolla",
            "1 chorizo"
        ]
    );
}

#[test]
fn omelette_with_a_correction() {
    assert_eq!(
        ingredient_lines("un kilo de patatas dos huevos no tres huevos y una cebolla"),
        ["1 kilo de patatas", "3 huevos", "1 cebolla"]
    );
    assert_eq!(
        ingredient_lines("dos huevos, no, tres, y aceite"),
        ["3 huevos", "Aceite"]
    );
}

#[test]
fn corrections_keep_what_was_not_repeated() {
    assert_eq!(
        ingredient_lines("doscientos gramos de harina perdón trescientos y cien de azúcar"),
        ["300 gramos de harina", "100 de azúcar"]
    );
    assert_eq!(
        ingredient_lines("medio litro de leche y dos cucharadas de harina no perdón de maicena"),
        ["Medio litro de leche", "2 cucharadas de maicena"]
    );
}

#[test]
fn market_quantities() {
    assert_eq!(
        ingredient_lines(
            "kilo y medio de patatas cuarto y mitad de carne picada tres cuartos de kilo de tomates y un cuarto de litro de nata"
        ),
        [
            "1 kilo y medio de patatas",
            "375 g de carne picada",
            "750 g de tomates",
            "250 ml de nata"
        ]
    );
}

#[test]
fn large_and_compound_numbers() {
    assert_eq!(
        ingredient_lines("mil doscientos cincuenta gramos de harina treinta y cinco gramos de levadura y ciento veinte mililitros de agua"),
        ["1250 gramos de harina", "35 gramos de levadura", "120 mililitros de agua"]
    );
}

#[test]
fn vague_amounts_stay_as_said() {
    assert_eq!(
        ingredient_lines("eh un poco de sal una pizca de pimienta un chorrito de aceite y perejil"),
        [
            "Un poco de sal",
            "Una pizca de pimienta",
            "Un chorrito de aceite",
            "Perejil"
        ]
    );
}

#[test]
fn foods_in_a_row_without_amounts() {
    assert_eq!(
        ingredient_lines("harina azúcar aceite de oliva sal y pimienta"),
        ["Harina", "Azúcar", "Aceite de oliva", "Sal", "Pimienta"]
    );
}

#[test]
fn text_with_punctuation_and_digits() {
    let tidy = ingredients(
        "Es para 6 personas. Lleva 1,5 kg de pollo, 2 tomates maduros, pelados y picados, una lata de 200 gramos de atún y sal al gusto.",
    );
    assert_eq!(tidy.servings, Some(6));
    assert_eq!(
        tidy.text.lines().collect::<Vec<_>>(),
        [
            "1,5 kg de pollo",
            "2 tomates maduros, pelados y picados",
            "1 lata de 200 gramos de atún",
            "Sal al gusto"
        ]
    );
}

#[test]
fn ranges_and_halves() {
    assert_eq!(
        ingredient_lines("dos o tres dientes de ajo dos vasos y medio de caldo y media cebolla"),
        [
            "2-3 dientes de ajo",
            "2 vasos y medio de caldo",
            "Media cebolla"
        ]
    );
}

#[test]
fn closing_words_are_not_ingredients() {
    assert_eq!(
        ingredient_lines("un pollo y también dos limones y ya está"),
        ["1 pollo", "2 limones"]
    );
}

// --- Guiadas: pasos ---

#[test]
fn steps_with_spoken_markers() {
    assert_eq!(
        steps("primero pelas las patatas y las cortas luego las fríes a fuego lento y por último añades los huevos y cuajas la tortilla"),
        [
            "Pelas las patatas y las cortas",
            "Las fríes a fuego lento",
            "Añades los huevos y cuajas la tortilla"
        ]
    );
}

#[test]
fn steps_with_times_and_temperatures() {
    assert_eq!(
        steps("calentamos el horno a ciento ochenta grados después metemos el bizcocho cuarenta minutos y cuando esté dorado lo sacamos"),
        [
            "Calentamos el horno a 180 grados",
            "Después metemos el bizcocho 40 minutos",
            "Cuando esté dorado lo sacamos"
        ]
    );
}

#[test]
fn steps_with_a_corrected_time() {
    assert_eq!(
        steps("cocer diez minutos no perdón quince minutos a fuego lento"),
        ["Cocer 15 minutos a fuego lento"]
    );
    assert_eq!(
        steps("se hornea a doscientos grados, no, a ciento ochenta, media hora"),
        ["Se hornea a 180 grados, media hora"]
    );
}

#[test]
fn steps_do_not_break_inside_an_action() {
    assert_eq!(
        steps("remover hasta que hierva y dejar reposar cinco minutos"),
        ["Remover hasta que hierva y dejar reposar 5 minutos"]
    );
    assert_eq!(steps("no tapar la olla"), ["No tapar la olla"]);
}

#[test]
fn verbs_one_after_another_without_markers() {
    assert_eq!(
        steps("se pelan las patatas se cortan en rodajas se fríen en aceite"),
        [
            "Se pelan las patatas",
            "Se cortan en rodajas",
            "Se fríen en aceite"
        ]
    );
}

// --- Nombre y truco ---

#[test]
fn dish_names() {
    assert_eq!(
        title("pues esto es la tortilla de patatas de mi madre"),
        "La tortilla de patatas de mi madre"
    );
    assert_eq!(title("Se llama arroz con leche."), "Arroz con leche");
    assert_eq!(
        title("bizcocho de los tres chocolates"),
        "Bizcocho de los tres chocolates"
    );
    let tidy = tidy_dictation(
        DictationSection::Title,
        "lentejas para seis personas",
        &catalog(),
    );
    assert_eq!((tidy.text.as_str(), tidy.servings), ("Lentejas", Some(6)));
}

#[test]
fn notes_keep_the_words() {
    let tidy = tidy_dictation(
        DictationSection::Note,
        "eh el pimentón fuera del fuego. si no se quema",
        &catalog(),
    );
    assert_eq!(tidy.text, "El pimentón fuera del fuego. Si no se quema");
}

// --- De corrido ---

#[test]
fn whole_recipe_in_one_go() {
    let told = arrange_dictation(
        "a ver te voy a contar cómo se hacen las lentejas de mi madre para cuatro personas lleva medio kilo de lentejas dos zanahorias y un chorizo primero pones las lentejas en agua luego echas todo en la olla y lo dejas cuarenta minutos",
        &catalog(),
    );
    assert_eq!(told.servings, Some(4));
    assert_eq!(told.fields.title, "Las lentejas de mi madre");
    assert_eq!(
        told.fields.ingredients.lines().collect::<Vec<_>>(),
        ["Medio kilo de lentejas", "2 zanahorias", "1 chorizo"]
    );
    assert_eq!(
        told.fields.steps.lines().collect::<Vec<_>>(),
        [
            "Pones las lentejas en agua",
            "Echas todo en la olla y lo dejas 40 minutos"
        ]
    );
    let doc = build_written_recipe(&told.fields, None, &catalog()).expect("receta");
    assert_eq!(doc.ingredients.len(), 3);
    assert_eq!(doc.ingredients[0].normalized_grams, Some(500.0));
    assert_eq!(doc.steps.len(), 2);
}

#[test]
fn whole_recipe_without_any_cue_word() {
    let told = arrange_dictation(
        "arroz con leche un litro de leche cien gramos de arroz y cincuenta gramos de azúcar se cuece el arroz en la leche media hora",
        &catalog(),
    );
    assert_eq!(told.servings, None);
    assert_eq!(told.fields.title, "Arroz con leche");
    assert_eq!(
        told.fields.ingredients.lines().collect::<Vec<_>>(),
        [
            "1 litro de leche",
            "100 gramos de arroz",
            "50 gramos de azúcar"
        ]
    );
    assert_eq!(
        told.fields.steps,
        "Se cuece el arroz en la leche media hora"
    );
}

#[test]
fn gazpacho_with_pronouns() {
    let told = arrange_dictation(
        "gazpacho necesitas un kilo de tomates un pepino un pimiento verde un diente de ajo aceite vinagre y sal lo trituras todo y lo metes en la nevera dos horas",
        &catalog(),
    );
    assert_eq!(told.fields.title, "Gazpacho");
    assert_eq!(
        told.fields.ingredients.lines().collect::<Vec<_>>(),
        [
            "1 kilo de tomates",
            "1 pepino",
            "1 pimiento verde",
            "1 diente de ajo",
            "Aceite",
            "Vinagre",
            "Sal"
        ]
    );
    assert_eq!(
        told.fields.steps,
        "Lo trituras todo y lo metes en la nevera 2 horas"
    );
}

#[test]
fn croquettes_where_the_first_step_starts_with_se_hace() {
    let told = arrange_dictation(
        "hoy voy a hacer croquetas de jamón de mi abuela hace falta medio litro de leche cien gramos de mantequilla cien de harina y jamón picado se hace la bechamel y se añade la harina luego la leche poco a poco y el jamón se deja enfriar y se hacen las croquetas",
        &catalog(),
    );
    assert_eq!(told.fields.title, "Croquetas de jamón de mi abuela");
    assert_eq!(told.fields.ingredients.lines().count(), 4);
    assert_eq!(
        told.fields.steps.lines().collect::<Vec<_>>(),
        [
            "Se hace la bechamel y se añade la harina",
            "La leche poco a poco y el jamón",
            "Se deja enfriar y se hacen las croquetas"
        ]
    );
}

#[test]
fn paella_with_punctuation() {
    let told = arrange_dictation(
        "Paella valenciana para 6. 600 gramos de arroz, 1 pollo, 200 gramos de judías verdes y azafrán. Sofríes el pollo, echas el agua y cuando hierva echas el arroz.",
        &catalog(),
    );
    assert_eq!(told.servings, Some(6));
    assert_eq!(told.fields.title, "Paella valenciana");
    assert_eq!(told.fields.ingredients.lines().count(), 4);
    assert_eq!(
        told.fields.steps.lines().collect::<Vec<_>>(),
        [
            "Sofríes el pollo, echas el agua",
            "Cuando hierva echas el arroz"
        ]
    );
}

#[test]
fn the_next_day_stays_with_its_action() {
    assert_eq!(
        steps("dejas las lentejas en remojo la noche de antes al día siguiente las pones a cocer con agua fría"),
        [
            "Dejas las lentejas en remojo la noche de antes",
            "Al día siguiente las pones a cocer con agua fría"
        ]
    );
    assert_eq!(
        ingredient_lines("cuatro filetes de ternera bueno mejor seis filetes y pan rallado"),
        ["6 filetes de ternera", "Pan rallado"]
    );
}

#[test]
fn long_dictation_keeps_every_step() {
    let one =
        "luego echas un poco más de caldo caliente y remueves despacio con la cuchara de madera ";
    let text = one.repeat(40);
    assert!(text.chars().count() > 2_500);
    assert_eq!(steps(&text).len(), 40);
}

// --- Datos que no se dijeron ---

#[test]
fn what_was_not_said_is_asked_and_not_invented() {
    let mut told = arrange_dictation("croquetas lleva harina leche y sal", &catalog());
    assert_eq!(told.fields.ingredients, "Harina\nLeche\nSal");
    let marks = review_marks(&told.fields, told.servings.is_some(), &catalog());
    let fields: Vec<_> = marks.iter().map(|m| m.field).collect();
    assert_eq!(
        fields,
        [
            DictationReviewField::Servings,
            DictationReviewField::IngredientQuantity,
            DictationReviewField::IngredientQuantity,
            DictationReviewField::Steps
        ]
    );
    assert_eq!(marks[1].question, "¿Qué cantidad de harina?");

    told.fields.ingredients = "200 g de harina\nMedio litro de leche".to_string();
    told.fields.steps = "Mezclar".to_string();
    assert!(review_marks(&told.fields, true, &catalog()).is_empty());
}

#[test]
fn silence_and_noise_give_nothing() {
    for section in [
        DictationSection::Title,
        DictationSection::Ingredients,
        DictationSection::Steps,
        DictationSection::Free,
    ] {
        for text in [
            "",
            "  ",
            "eh",
            "...",
            "no",
            "perdón",
            "y",
            "para",
            "no perdón",
        ] {
            let _ = tidy_dictation(section, text, &catalog());
            let _ = arrange_dictation(text, &catalog());
        }
        assert_eq!(tidy_dictation(section, "eh pues", &catalog()).text, "");
    }
}
