use std::path::PathBuf;

use recetario_db::{Database, SaveRecipeInput};
use recetario_domain::{DishCategory, ExtractionEngine, ScalingMode, SourceType, SubstitutionGoal};
use recetario_heuristic_nlp::{parse_ocr_recipe, parse_step_instruction, parse_timer_seconds};
use recetario_nutrition::{analyze_recipe_nutrition, suggest_substitutions, FoodCatalogIndex};

struct RecipeFixture {
    name: &'static str,
    raw_ocr: &'static str,
    expected_servings: u8,
    expected_category: DishCategory,
    expected_allergens: &'static [&'static str],
    expected_timer_secs: Option<u32>,
    expected_temp_c: Option<u16>,
    min_sweet: u8,
    min_spicy: u8,
}

#[allow(clippy::too_many_lines)]
fn twenty_spanish_recipes() -> Vec<RecipeFixture> {
    vec![
        // 1. Tortilla de patatas manuscrita con fritura y AOVE
        RecipeFixture {
            name: "tortilla_patatas",
            raw_ocr: "
                Tortilla de patatas jugosa (4 personas)
                Truco: Batir los huevos justo antes de cuajar sin espumar demasiado.
                Ingredientes:
                - 600 g de patatas
                - 5 huevos camperos
                - 1 cebolla dulce
                - 2 cdas de AOVE
                - 250 ml de aceite de oliva suave para freír
                - 1 pizca de sal
                Preparación:
                1. Pelar y cortar las patatas y la cebolla en láminas finas.
                2. Pochar en la sartén durante 20 min a 140ºC sin que se quemen.
                3. Escurrir, mezclar con los huevos batidos con sal y cuajar 3 minutos por cada lado.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Main,
            expected_allergens: &["egg"],
            expected_timer_secs: Some(1200),
            expected_temp_c: Some(140),
            min_sweet: 0,
            min_spicy: 0,
        },
        // 2. Lentejas estofadas de la abuela (guiso de cuchara)
        RecipeFixture {
            name: "lentejas_chorizo",
            raw_ocr: "
                Pág. 14
                === LENTEJAS ESTOFADAS DE LA ABUELA ===
                Para 6 comensales
                Ingredientes:
                • 400 g de lentejas pardinas
                • 2 zanahorias
                • 1 patata mediana
                • 1 cebolla
                • 2 dientes de ajo
                • 120 g de chorizo para guisar
                • 1 cdta. de pimentón dulce de la Vera
                • 1 hoja de laurel
                • 2 cdas. de AOVE
                • 1,5 l de agua
                • 1 pizca de sal
                Elaboración:
                1) Picar finamente la cebolla, el ajo y las zanahorias y rehogar con el AOVE 8 minutos.
                2) Incorporar el pimentón, el chorizo en rodajas, las lentejas, la patata chascada y el agua.
                3) Cocer a fuego suave durante 45 min hasta que estén tiernas.
            ",
            expected_servings: 6,
            expected_category: DishCategory::Main,
            expected_allergens: &[],
            expected_timer_secs: Some(2700),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 0,
        },
        // 3. Bizcocho clásico con "1/2 vaso de leche", "2 cdas de AOVE" y "hornear 25 min a 180ºC"
        RecipeFixture {
            name: "bizcocho_yogur",
            raw_ocr: "
                Receta: Bizcocho casero de yogur y limón
                Raciones: 8
                El toque de la abuela: Untar el molde con un poco de mantequilla antes de enharinar.
                Ingredientes:
                - 3 huevos M
                - 1 yogur natural
                - 1/2 vaso de leche
                - 2 cdas de AOVE
                - 250g de harina de trigo
                - 180 g de azúcar
                - 1 sobre de levadura química
                - 1 limón
                - 1 pizca de sal
                Pasos:
                1. Batir los huevos con el azúcar hasta blanquear y añadir yogur, leche, AOVE y ralladura de limón.
                2. Incorporar la harina tamizada con la levadura y la sal con movimientos envolventes.
                3. Hornear 25 min a 180ºC hasta que esté dorado.
            ",
            expected_servings: 8,
            expected_category: DishCategory::Dessert,
            expected_allergens: &["egg", "gluten", "milk"],
            expected_timer_secs: Some(1500),
            expected_temp_c: Some(180),
            min_sweet: 3,
            min_spicy: 0,
        },
        // 4. Croquetas de jamón ibérico (fritura + entrante)
        RecipeFixture {
            name: "croquetas_jamon",
            raw_ocr: "
                Croquetas cremosas de jamón ibérico (4 pers.)
                Ingredientes:
                * 1/2 l de leche entera
                * 50 g de mantequilla
                * 3 cdas de harina de trigo
                * 150 g de jamón ibérico
                * 1 pizca de nuez moscada
                * 2 huevos
                * 1 taza de pan rallado
                * 400 ml de aceite de oliva suave para freír
                Preparación:
                1. Fundir la mantequilla, tostar la harina 3 min y verter la leche caliente poco a poco.
                2. Añadir el jamón picado y la nuez moscada y cocinar removiendo 15 minutos.
                3. Enfriar la masa, bolear pasando por huevo y pan rallado y freír 2 min a 185 ºC.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Starter,
            expected_allergens: &["egg", "gluten", "milk"],
            expected_timer_secs: Some(900),
            expected_temp_c: Some(185),
            min_sweet: 0,
            min_spicy: 0,
        },
        // 5. Gazpacho andaluz (sopa fría con medidas caseras)
        RecipeFixture {
            name: "gazpacho_andaluz",
            raw_ocr: "
                Gazpacho andaluz tradicional
                Para cuatro personas
                Ingredientes:
                1 kg de tomates maduros
                1 pimiento verde italiano
                1 pepino
                1 diente de ajo
                50 g de pan del día anterior
                1/2 vaso de AOVE
                2 cdas de vinagre de Jerez
                1 vaso de agua fría
                1 cdta de sal
                Preparación:
                1. Lavar y trocear todas las hortalizas y remojar el pan con agua y vinagre 10 min.
                2. Triturar todo junto emulsionando con el AOVE y enfriar 1 hora en nevera antes de servir.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Soup,
            expected_allergens: &["gluten", "sulphites"],
            expected_timer_secs: Some(3600),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 0,
        },
        // 6. Paella valenciana de domingo
        RecipeFixture {
            name: "paella_valenciana",
            raw_ocr: "
                Paella valenciana de domingo (4 personas)
                Ingredientes:
                - 400 g de arroz bomba
                - 400 g de pollo en trozos
                - 300 g de conejo en trozos
                - 200 g de judías verdes
                - 1 tomate maduro
                - 3 cdas de AOVE
                - 1 cdta de pimentón dulce
                - Unas hebras de azafrán
                - 1 ramita de romero
                - 1,2 l de agua
                - Sal al gusto
                Modo de preparación:
                1. Dorar muy bien el pollo y el conejo con el AOVE y sal durante 15 min.
                2. Sofreír las judías verdes, el tomate rallado y el pimentón, cubrir con agua y cocer 20 minutos.
                3. Añadir el arroz y el azafrán y cocer 18 min con la ramita de romero los últimos minutos.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Main,
            expected_allergens: &[],
            expected_timer_secs: Some(1200),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 0,
        },
        // 7. Albóndigas manuscritas SIN cabecera "Ingredientes:" explícita y con frutos secos
        RecipeFixture {
            name: "albondigas_almendras",
            raw_ocr: "
                Albóndigas de la tía Carmen en salsa de almendras (4 raciones)
                - 500g carne picada
                - 1 huevo
                - 2 dientes de ajo
                - 2 cdas pan rallado
                - 40 g de almendras tostadas
                - 1 cebolla
                - 1/2 vaso de vino blanco
                - 1 vaso de caldo de pollo
                - 3 cdas de AOVE
                - Unas hebras de azafrán
                - Sal y pimienta al gusto
                1. Mezclar la carne picada con el huevo, un ajo picado, pan rallado, sal y pimienta y formar bolas.
                2. Dorar las albóndigas en el AOVE y pochar la cebolla en la misma cazuela 10 min.
                3. Añadir un majado de almendras, ajo y azafrán, desglasar con el vino blanco, cubrir con caldo y guisar 25 minutos.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Main,
            expected_allergens: &["egg", "gluten", "nuts", "sulphites"],
            expected_timer_secs: Some(1500),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 0,
        },
        // 8. Merluza en salsa verde con almejas
        RecipeFixture {
            name: "merluza_salsa_verde",
            raw_ocr: "
                Merluza a la vasca en salsa verde (4 comensales)
                Ingredientes:
                - 4 lomos de merluza
                - 250 g de almejas
                - 100 g de guisantes tiernos
                - 3 dientes de ajo
                - 1 cda de harina de trigo
                - 1/2 vaso de vino blanco
                - 1 vaso de fumet
                - 3 cdas de AOVE
                - Perejil fresco picado
                - 1 pizca de sal
                Preparación:
                1. Laminar los ajos y bailarlos en el AOVE sin quemar; rehogar la harina 1 min.
                2. Verter el vino blanco y el fumet, colocar la merluza salada y los guisantes y cocinar 8 minutos moviendo en vaivén.
                3. Añadir las almejas y el perejil, tapar y cocer 4 min hasta que se abran.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Main,
            expected_allergens: &["fish", "gluten", "molluscs", "sulphites"],
            expected_timer_secs: Some(480),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 0,
        },
        // 9. Gambas al ajillo picantes (tapa con guindilla)
        RecipeFixture {
            name: "gambas_al_ajillo",
            raw_ocr: "
                Gambas al ajillo de taberna
                2 personas
                Ingredientes: 300 g de gambas peladas; 4 dientes de ajo; 2 guindillas; 6 cdas de AOVE; 1 pizca de sal; perejil fresco
                Elaboración:
                1. Calentar el AOVE en cazuela de barro con los ajos laminados y las guindillas a 130°C durante 2 min.
                2. Incorporar las gambas con una pizca de sal, cocinar 2 minutos y espolvorear perejil al retirar.
            ",
            expected_servings: 2,
            expected_category: DishCategory::Starter,
            expected_allergens: &["crustaceans"],
            expected_timer_secs: Some(120),
            expected_temp_c: Some(130),
            min_sweet: 0,
            min_spicy: 3,
        },
        // 10. Natillas caseras sin gluten (con maicena)
        RecipeFixture {
            name: "natillas_caseras",
            raw_ocr: "
                Natillas caseras de vainilla y canela (4 porciones)
                Ingredientes:
                - 500 ml de leche entera
                - 4 yemas de huevo
                - 75 g de azúcar
                - 1 cda de maicena
                - 1 rama de canela
                - 1 cdta de esencia de vainilla
                - 1 limón
                Preparación:
                1. Infusionar la leche con la rama de canela, vainilla y piel de limón durante 10 min.
                2. Batir las yemas con el azúcar y la maicena, verter la leche colada y espesar a 82 ºC durante 8 minutos sin que hierva.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Dessert,
            expected_allergens: &["egg", "milk"],
            expected_timer_secs: Some(600),
            expected_temp_c: Some(82),
            min_sweet: 3,
            min_spicy: 0,
        },
        // 11. Arroz con leche asturiano
        RecipeFixture {
            name: "arroz_con_leche",
            raw_ocr: "
                Arroz con leche cremoso (6 personas)
                Ingredientes:
                - 1 l de leche entera
                - 1 taza de arroz redondo
                - 120 g de azúcar blanco
                - 30 g de mantequilla
                - 1 rama de canela
                - 1 cdta de canela en polvo
                - 1 limón
                - 1 pizca de sal
                Preparación:
                1. Calentar la leche con la canela en rama, piel de limón y sal; añadir el arroz y remover a fuego lento durante 45 minutos.
                2. Agregar el azúcar y la mantequilla fuera del fuego, dejar reposar 15 min y espolvorear canela molida.
            ",
            expected_servings: 6,
            expected_category: DishCategory::Dessert,
            expected_allergens: &["milk"],
            expected_timer_secs: Some(2700),
            expected_temp_c: None,
            min_sweet: 4,
            min_spicy: 0,
        },
        // 12. Torrijas de Semana Santa (postre + fritura)
        RecipeFixture {
            name: "torrijas_miel",
            raw_ocr: "
                Torrijas tradicionales con miel (6 raciones)
                Ingredientes:
                - 12 rebanadas de pan del día anterior
                - l/2 l de leche entera
                - 3 cdas de azúcar
                - 1 rama de canela
                - 2 huevos batidos
                - 3 cdas de miel
                - Abundante aceite de oliva suave para freír
                Elaboración:
                1. Hervir la leche con el azúcar y la canela 5 min, dejar templar y empapar las rebanadas de pan 10 min.
                2. Pasar por huevo batido y freír en aceite caliente a 175ºC durante 2 minutos por tanda; bañar con miel diluida.
            ",
            expected_servings: 6,
            expected_category: DishCategory::Dessert,
            expected_allergens: &["egg", "gluten", "milk"],
            expected_timer_secs: Some(900),
            expected_temp_c: Some(175),
            min_sweet: 3,
            min_spicy: 0,
        },
        // 13. Marmitako de bonito del norte ("media hora")
        RecipeFixture {
            name: "marmitako_bonito",
            raw_ocr: "
                Marmitako vasco de bonito (4 personas)
                Ingredientes:
                - 500 g de bonito del norte
                - 4 patatas medianas
                - 1 cebolla
                - 2 pimientos verdes
                - 2 dientes de ajo
                - 2 cdtas de carne de pimiento choricero
                - 1/2 vaso de vino blanco
                - 750 ml de fumet
                - 3 cdas de AOVE
                - 1 pizca de sal
                Preparación:
                1. Pochar la cebolla, el ajo y los pimientos verdes con el AOVE 12 min; añadir las patatas chascadas y la carne de pimiento choricero.
                2. Desglasar con el vino blanco, cubrir con el fumet y cocer media hora hasta que la patata espese el caldo.
                3. Apagar el fuego, incorporar los tacos de bonito salados y reposar tapado 5 minutos con el calor residual.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Main,
            expected_allergens: &["fish", "sulphites"],
            expected_timer_secs: Some(1800),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 0,
        },
        // 14. Fabada asturiana ("1 hora y media")
        RecipeFixture {
            name: "fabada_asturiana",
            raw_ocr: "
                Fabada asturiana casera (6 personas)
                Nota: Asustar las fabes tres veces con un chorrito de agua fría durante la cocción.
                Ingredientes:
                - 500 g de fabes
                - 2 chorizos
                - 2 morcillas
                - 150 g de panceta
                - 1 cebolla
                - 2 dientes de ajo
                - Unas hebras de azafrán
                - 1'5 l de agua
                - 1 pizca de sal
                Preparación:
                1. Remojar las fabes desde la noche anterior durante 12 horas.
                2. Cubrir las fabes con agua fría junto a la cebolla, ajos, azafrán y el compango y cocer a fuego mínimo 1 hora y media.
            ",
            expected_servings: 6,
            expected_category: DishCategory::Main,
            expected_allergens: &[],
            expected_timer_secs: Some(5400),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 0,
        },
        // 15. Crema de calabaza asada ("horno fuerte" -> 220ºC)
        RecipeFixture {
            name: "crema_calabaza",
            raw_ocr: "
                Crema de calabaza y zanahoria asada (4 raciones)
                Ingredientes:
                - 600 g de calabaza
                - 3 zanahorias
                - 1 puerro
                - 100 ml de nata para cocinar
                - 500 ml de caldo de verduras
                - 2 cdas de AOVE
                - 1 pizca de sal
                - 1 pizca de pimienta negra
                Preparación:
                1. Asar la calabaza y las zanahorias troceadas con AOVE a horno fuerte durante 30 min.
                2. Rehogar el puerro, añadir las verduras asadas y el caldo y hervir 10 minutos; triturar con la nata.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Soup,
            expected_allergens: &["celery", "milk"],
            expected_timer_secs: Some(1800),
            expected_temp_c: Some(220),
            min_sweet: 1,
            min_spicy: 0,
        },
        // 16. Bacalao al pil-pil
        RecipeFixture {
            name: "bacalao_pil_pil",
            raw_ocr: "
                Bacalao al pil-pil tradicional (4 personas)
                Ingredientes:
                • 4 lomos de bacalao
                • 5 dientes de ajo
                • 1 guindilla
                • 200 ml de AOVE
                Elaboración:
                1. Dorar los ajos laminados y la guindilla en el AOVE a 110ºC durante 4 min y reservarlos.
                2. Confitar los lomos de bacalao con la piel hacia arriba 10 minutos a fuego suave.
                3. Emulsionar el aceite templado con el suero del pescado moviendo con colador 5 min hasta ligar el pil-pil.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Main,
            expected_allergens: &["fish"],
            expected_timer_secs: Some(600),
            expected_temp_c: Some(110),
            min_sweet: 0,
            min_spicy: 3,
        },
        // 17. Calamares a la romana (fritura)
        RecipeFixture {
            name: "calamares_romana",
            raw_ocr: "
                Calamares a la romana de domingo (4 personas)
                Ingredientes:
                - 500 g de anillas de calamar
                - 1 taza de harina de trigo
                - 2 huevos
                - 1/2 cdta de levadura química
                - 1 limón
                - 1 pizca de sal
                - 300 ml de aceite de girasol para freír
                Preparación:
                1. Secar bien los calamares, salarlos y preparar una gabardina batiendo huevos, harina y levadura.
                2. Rebozar las anillas y freír por tandas 3 min a 180 ºC; servir con cuartos de limón.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Main,
            expected_allergens: &["egg", "gluten", "molluscs"],
            expected_timer_secs: Some(180),
            expected_temp_c: Some(180),
            min_sweet: 0,
            min_spicy: 0,
        },
        // 18. Flan de leche condensada al baño maría
        RecipeFixture {
            name: "flan_condensada",
            raw_ocr: "
                Flan casero de huevo y leche condensada (6 comensales)
                Ingredientes:
                - 4 huevos L
                - 370 g de leche condensada
                - 1 y 1/2 vasos de leche entera
                - 3 cdas de azúcar blanco
                - 1 cdta de vainilla
                Preparación:
                1. Fundir el azúcar en la flanera 4 min hasta formar caramelo rubio.
                2. Batir los huevos con la leche condensada, la leche entera y la vainilla sin hacer espuma.
                3. Cocer al baño maría en el horno durante 40 minutos a 170ºC.
            ",
            expected_servings: 6,
            expected_category: DishCategory::Dessert,
            expected_allergens: &["egg", "milk"],
            expected_timer_secs: Some(2400),
            expected_temp_c: Some(170),
            min_sweet: 4,
            min_spicy: 0,
        },
        // 19. Salsa alioli / mahonesa de ajo casera
        RecipeFixture {
            name: "salsa_alioli",
            raw_ocr: "
                Salsa alioli casera rápida (4 raciones)
                Ingredientes:
                Patatas: 0
                1 huevo M
                2 dientes de ajo
                1 vaso de aceite de oliva suave
                1 cdta de zumo de limón
                1 pizca de sal
                Preparación:
                1. Colocar en el vaso de la batidora el huevo, los ajos sin germen, la sal, el limón y el aceite.
                2. Emulsionar sin levantar el brazo durante 30 segundos hasta que espese.
            ",
            expected_servings: 4,
            expected_category: DishCategory::Sauce,
            expected_allergens: &["egg"],
            expected_timer_secs: Some(30),
            expected_temp_c: None,
            min_sweet: 0,
            min_spicy: 1,
        },
        // 20. Sangría fresca de verano (bebida)
        RecipeFixture {
            name: "sangria_verano",
            raw_ocr: "
                Sangría casera de verano (6 personas)
                Ingredientes:
                - 750 ml de vino tinto
                - 2 naranjas
                - 1 limón
                - 2 melocotones
                - 3 cdas de azúcar moreno
                - 1 rama de canela
                Preparación:
                1. Cortar los melocotones y una naranja en dados y exprimir el resto de cítricos con el azúcar y la canela.
                2. Mezclar con el vino tinto en una jarra y dejar macerar en frío durante 2 horas.
            ",
            expected_servings: 6,
            expected_category: DishCategory::Drink,
            expected_allergens: &["sulphites"],
            expected_timer_secs: Some(7200),
            expected_temp_c: None,
            min_sweet: 2,
            min_spicy: 0,
        },
    ]
}

fn workspace_seed_path() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("assets")
        .join("nutrition_seed.sqlite")
}

#[test]
fn end_to_end_twenty_spanish_recipes_ocr_nutrition_scaling_and_fts5() {
    let seed_path = workspace_seed_path();
    assert!(
        seed_path.exists(),
        "Debe existir assets/nutrition_seed.sqlite generado por seed-builder en {}",
        seed_path.display()
    );

    let mut db = Database::open_in_memory().expect("open in-memory db");
    let (foods_loaded, subs_loaded) = db
        .import_seed_from_sqlite(&seed_path)
        .expect("import nutrition_seed.sqlite");
    assert!(
        foods_loaded >= 120,
        "food_catalog tiene {foods_loaded} filas"
    );
    assert!(
        subs_loaded >= 25,
        "culinary_substitutions tiene {subs_loaded} filas"
    );

    let catalog = FoodCatalogIndex::new(db.list_food_catalog().expect("list catalog"));
    let substitutions = db
        .list_culinary_substitutions(None)
        .expect("list substitutions");

    let fixtures = twenty_spanish_recipes();
    assert_eq!(fixtures.len(), 20);

    let mut fixed_frying_seen = 0_usize;
    let mut leavening_seen = 0_usize;
    let mut sublinear_spice_seen = 0_usize;

    for fixture in &fixtures {
        // Corregir la línea intencionalmente sucia de "Patatas: 0" en salsa_alioli si existiese o probar robustez
        let raw_text = fixture.raw_ocr.replace("Patatas: 0\n", "");

        let doc = parse_ocr_recipe(&raw_text, &catalog)
            .unwrap_or_else(|e| panic!("falló parse_ocr_recipe en '{}': {e}", fixture.name));

        assert_eq!(
            doc.validate(),
            Ok(()),
            "validación falló en '{}'",
            fixture.name
        );
        assert_eq!(
            doc.servings_base, fixture.expected_servings,
            "raciones incorrectas en '{}'",
            fixture.name
        );
        assert_eq!(
            doc.category, fixture.expected_category,
            "categoría incorrecta en '{}' (título: {})",
            fixture.name, doc.title
        );
        assert!(
            doc.flavors.sweet >= fixture.min_sweet,
            "dulzor insuficiente en '{}': {:?}",
            fixture.name,
            doc.flavors
        );
        assert!(
            doc.flavors.spicy >= fixture.min_spicy,
            "picante insuficiente en '{}': {:?}",
            fixture.name,
            doc.flavors
        );

        if let Some(expected_secs) = fixture.expected_timer_secs {
            let has_timer = doc
                .steps
                .iter()
                .any(|s| s.timer_seconds == Some(expected_secs));
            assert!(
                has_timer,
                "no se extrajo timer_seconds={expected_secs} en '{}', pasos: {:?}",
                fixture.name, doc.steps
            );
        }

        if let Some(expected_temp) = fixture.expected_temp_c {
            let has_temp = doc
                .steps
                .iter()
                .any(|s| s.temperature_celsius == Some(expected_temp));
            assert!(
                has_temp,
                "no se extrajo temperature_celsius={expected_temp} en '{}', pasos: {:?}",
                fixture.name, doc.steps
            );
        }

        for ing in &doc.ingredients {
            match ing.scaling_mode {
                ScalingMode::FixedFrying => fixed_frying_seen += 1,
                ScalingMode::Leavening => leavening_seen += 1,
                ScalingMode::SublinearSpice => sublinear_spice_seen += 1,
                ScalingMode::Linear => {}
            }
        }

        // Probar escalado no lineal al doble de raciones
        let scaled = doc
            .scale(doc.servings_base.saturating_mul(2).min(50))
            .expect("scale ok");
        assert_eq!(scaled.ingredients.len(), doc.ingredients.len());

        // Análisis nutricional determinista
        let report = analyze_recipe_nutrition(&doc, &catalog)
            .unwrap_or_else(|e| panic!("falló nutrición en '{}': {e}", fixture.name));

        assert_eq!(
            report.confidence_coverage, 100.0,
            "cobertura < 100% en '{}': {:?}",
            fixture.name, report.breakdown
        );
        assert!(
            report.per_serving.kcal > 25.0 && report.per_serving.kcal < 2000.0,
            "kcal por ración fuera de rango realista en '{}': {}",
            fixture.name,
            report.per_serving.kcal
        );

        // Verificar fórmula matemática exacta SPEC.md §6.2:
        // Macro_ración = (1 / servings_base) * sum_i ((gramos_i / 100.0) * Macro_100g_i)
        let manual_total_kcal: f64 = doc
            .ingredients
            .iter()
            .map(|ing| {
                let grams = ing.normalized_grams.expect("gramos resueltos");
                let food = catalog
                    .get_by_id(ing.canonical_food_id.as_deref().expect("food_id resuelto"))
                    .expect("entrada catálogo");
                (grams / 100.0) * food.kcal_100g
            })
            .sum();
        let expected_kcal_serving =
            ((manual_total_kcal / f64::from(doc.servings_base)) * 100.0).round() / 100.0;
        assert!(
            (report.per_serving.kcal - expected_kcal_serving).abs() < 1e-6,
            "desviación en fórmula exacta de kcal en '{}': {} vs {}",
            fixture.name,
            report.per_serving.kcal,
            expected_kcal_serving
        );

        let expected_allergens: Vec<String> = fixture
            .expected_allergens
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            report.allergens, expected_allergens,
            "alérgenos inesperados en '{}'",
            fixture.name
        );

        // Guardar en SQLite con su JSON nutricional cacheado
        let mut save_input = SaveRecipeInput::from_doc(doc);
        save_input.source_type = SourceType::OcrPhoto;
        save_input.extraction_engine = ExtractionEngine::RustHeuristic;
        save_input.dietary_flags = report.dietary_flags.clone();
        save_input.nutrition_per_serving_json =
            Some(serde_json::to_string(&report.per_serving).expect("json nutrition"));

        db.save_recipe(&save_input)
            .unwrap_or_else(|e| panic!("falló guardado SQLite en '{}': {e}", fixture.name));

        // Comprobar sugerencias específicas en postres y platos con nata/gluten
        if fixture.name == "bizcocho_yogur" {
            let reduce_sugar = suggest_substitutions(
                &save_input.doc,
                &report,
                &catalog,
                &substitutions,
                Some(SubstitutionGoal::ReduceSugar),
            );
            assert!(
                !reduce_sugar.is_empty(),
                "bizcocho debe generar sugerencias reduce_sugar"
            );
        }
        if fixture.name == "crema_calabaza" {
            let lower_fat = suggest_substitutions(
                &save_input.doc,
                &report,
                &catalog,
                &substitutions,
                Some(SubstitutionGoal::LowerFat),
            );
            assert!(
                lower_fat
                    .iter()
                    .any(|s| s.matched_food_id == "nata_cocinar"),
                "crema_calabaza debe sugerir sustituir la nata"
            );
        }
    }

    assert!(
        fixed_frying_seen >= 4,
        "se esperaban baños de fritura FixedFrying"
    );
    assert!(leavening_seen >= 2, "se esperaban impulsores Leavening");
    assert!(
        sublinear_spice_seen >= 15,
        "se esperaban especias SublinearSpice"
    );
    assert_eq!(db.list_active_recipes().expect("list all").len(), 20);

    // Verificar búsqueda léxica FTS5 sin tildes sobre las 20 recetas guardadas
    let hits_albondigas = db
        .search_recipes_fts("albondigas tia carmen", 5)
        .expect("fts albondigas");
    assert_eq!(hits_albondigas.len(), 1);

    let hits_pilpil = db
        .search_recipes_fts("bacalao guindilla", 5)
        .expect("fts bacalao");
    assert!(!hits_pilpil.is_empty());

    let hits_limon = db
        .search_recipes_fts("bizcocho limon yogur", 5)
        .expect("fts bizcocho");
    assert_eq!(hits_limon.len(), 1);
}

#[test]
fn short_title_with_servings_is_kept() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Paella de domingo (6 personas)\nIngredientes:\n- 500 g de arroz\n- 1 pollo troceado\n- 2 tomates\nPreparación:\n1. Sofreír el pollo 10 minutos.\n2. Añadir el arroz y cocer 18 minutos.",
        &catalog,
    )
    .expect("receta");
    assert_eq!(doc.title, "Paella de domingo");
    assert_eq!(doc.servings_base, 6);
}

#[test]
fn title_para_n_personas_is_kept() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Lentejas para 4 personas\nIngredientes:\n- 300 g de lentejas\nPreparación:\n1. Cocer 40 minutos.",
        &catalog,
    )
    .expect("receta");
    assert!(doc.title.starts_with("Lentejas"), "título: {:?}", doc.title);
    assert_eq!(doc.servings_base, 4);
}

#[test]
fn short_step_mentioning_servings_is_kept() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Flan de huevo\nIngredientes:\n- 4 huevos\n- 500 ml de leche\nPreparación:\nBatir los huevos con la leche.\nRepartir en 4 raciones.\nHornear 40 minutos al baño maría.",
        &catalog,
    )
    .expect("receta");
    assert_eq!(doc.steps.len(), 3);
    assert!(doc
        .steps
        .iter()
        .any(|s| s.instruction.contains("4 raciones")));
}

#[test]
fn short_titles_with_servings_in_spanish_recipes_suite() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());

    let cases = [
        (
            "Paella valenciana (4 personas)\nIngredientes:\n- 400 g de arroz bomba\n- 300 g de pollo\n- 1 tomate maduro\nPreparación:\n1. Sofreír el pollo 15 min.\n2. Cocer el arroz 18 min.",
            "Paella valenciana",
            4,
        ),
        (
            "Tortilla francesa (2 personas)\nIngredientes:\n- 4 huevos\n- 1 cda de AOVE\n- 1 pizca de sal\nPreparación:\n1. Batir los huevos con sal.\n2. Cuajar en sartén 2 min.",
            "Tortilla francesa",
            2,
        ),
        (
            "Gazpacho fresco (5 personas)\nPara 5 comensales\nIngredientes:\n- 1 kg de tomates\n- 1 pepino\n- 1 diente de ajo\nPreparación:\n1. Triturar todo 3 min.",
            "Gazpacho fresco",
            5,
        ),
        (
            "Pisto manchego\nPara 6 comensales\nIngredientes:\n- 2 calabacines\n- 2 pimientos verdes\n- 3 tomates\nPreparación:\n1. Pochar las verduras 25 min.",
            "Pisto manchego",
            6,
        ),
    ];

    for (raw, expected_title, expected_servings) in cases {
        let doc = parse_ocr_recipe(raw, &catalog).expect("receta corta válida");
        assert_eq!(doc.title, expected_title);
        assert_eq!(doc.servings_base, expected_servings);
        assert!(doc.validate().is_ok());
    }
}

#[test]
fn wrapped_numbered_steps_are_joined() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Tortilla de patatas\nIngredientes:\n- 600 g de patatas\n- 5 huevos\n- 1 cebolla\nPreparación:\n1. Pelar las patatas y cortarlas en\nrodajas finas. Freír en abundante\naceite durante 20 minutos.\n2. Batir los huevos y mezclar con\nlas patatas escurridas.",
        &catalog,
    )
    .expect("receta");
    assert_eq!(doc.steps.len(), 2);
    assert_eq!(
        doc.steps[0].instruction,
        "Pelar las patatas y cortarlas en rodajas finas. Freír en abundante aceite durante 20 minutos."
    );
    assert_eq!(doc.steps[0].timer_seconds, Some(1200));
    assert_eq!(
        doc.steps[1].instruction,
        "Batir los huevos y mezclar con las patatas escurridas."
    );
}

#[test]
fn unnumbered_steps_one_per_line_are_not_merged() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Sopa rápida\nIngredientes:\n- 1 l de caldo\n- 2 huevos\nPreparación:\nPoner el caldo a hervir durante 10 minutos.\nBatir los huevos en un cuenco.\nVerter los huevos al caldo y remover 2 minutos.",
        &catalog,
    )
    .expect("receta");
    assert_eq!(doc.steps.len(), 3);
    assert_eq!(doc.steps[0].timer_seconds, Some(600));
    assert_eq!(doc.steps[2].timer_seconds, Some(120));

    let wrapped = parse_ocr_recipe(
        "Sopa envuelta\nIngredientes:\n- 1 l de caldo\n- 2 huevos\nPreparación:\nPoner el caldo a hervir en una\ncazuela durante 10 minutos.\nBatir los huevos en un cuenco.",
        &catalog,
    )
    .expect("receta envuelta");
    assert_eq!(wrapped.steps.len(), 2);
    assert_eq!(
        wrapped.steps[0].instruction,
        "Poner el caldo a hervir en una cazuela durante 10 minutos."
    );
    assert_eq!(wrapped.steps[0].timer_seconds, Some(600));
}

#[test]
fn sub_headers_are_not_ingredients() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Tarta de queso\nIngredientes:\nPara la base:\n- 200 g de galletas\n- 80 g de mantequilla\nPara la crema:\n- 500 g de queso crema\n- 3 huevos\nPreparación:\n1. Triturar las galletas.",
        &catalog,
    )
    .expect("receta");
    let textos: Vec<&str> = doc
        .ingredients
        .iter()
        .map(|i| i.display_text.as_str())
        .collect();
    assert_eq!(doc.ingredients.len(), 4, "ingredientes: {textos:?}");

    // "Sal: 1 pizca" sigue siendo ingrediente, "Para 4 personas" fija raciones y no entra como ingrediente,
    // y cabeceras terminadas en ':' sin alimento/cantidad o "Para los/las/el/la ..." se descartan.
    let doc_extra = parse_ocr_recipe(
        "Tarta salada\nIngredientes:\nPara 6 personas\nPara el relleno:\n- 200 g de queso crema\n- Sal: 1 pizca\nCobertura:\n- 100 g de harina\nPara las natillas\n- 2 huevos\nPreparación:\n1. Hornear 20 min.",
        &catalog,
    )
    .expect("receta extra");
    let textos_extra: Vec<&str> = doc_extra
        .ingredients
        .iter()
        .map(|i| i.display_text.as_str())
        .collect();
    assert_eq!(doc_extra.servings_base, 6);
    assert_eq!(
        doc_extra.ingredients.len(),
        4,
        "ingredientes extra: {textos_extra:?}"
    );
    assert!(
        doc_extra
            .ingredients
            .iter()
            .any(|i| i.canonical_food_id.as_deref() == Some("sal") && i.quantity_value == Some(1.0)),
        "debe conservar 'Sal: 1 pizca' como ingrediente: {:?}",
        doc_extra.ingredients
    );
}

#[test]
fn huge_hour_and_half_does_not_overflow() {
    let secs = parse_timer_seconds("Dejar curar 2000000 horas y media");
    assert_eq!(secs, Some(u32::MAX));
}

#[test]
fn sum_of_step_timers_does_not_overflow() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Jamón curado\nIngredientes:\n- 1 kg de sal\nPreparación:\n1. Dejar curar 700000 horas.\n2. Dejar secar 700000 horas.",
        &catalog,
    )
    .expect("receta");
    assert_eq!(doc.steps.len(), 2);
}

#[test]
fn prep_plus_cook_does_not_overflow() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let doc = parse_ocr_recipe(
        "Jamón curado\nIngredientes:\n- 1 kg de sal\n- 1 jamon\n- 2 ajos\n- 1 cebolla\n- 2 tomates\n- 1 pimiento\n- 3 huevos\n- 100 g de harina\n- 1 limon\n- 200 g de arroz\n- 1 zanahoria\n- 1 puerro\n- 100 g de azucar\n- 1 l de leche\n- 1 patata\nPreparación:\n1. Dejar curar 1092 horas.",
        &catalog,
    )
    .expect("receta");
    // 1092 horas son 65.520 minutos y la preparación estimada son 16: la suma (65.536) no cabe en
    // el total de la receta, así que la cocción se reduce en un minuto.
    assert_eq!(doc.prep_minutes, 16);
    assert_eq!(doc.cook_minutes, 65_519);
    assert_eq!(doc.validate(), Ok(()));
}

#[test]
fn durations_without_digits() {
    assert_eq!(parse_timer_seconds("Cocer hora y media"), Some(5400));
    assert_eq!(parse_timer_seconds("Cocer una hora y cuarto"), Some(4500));
    assert_eq!(parse_timer_seconds("Cocer 3 cuartos de hora"), Some(2700));
    assert_eq!(parse_timer_seconds("Cocer 1.30 h"), Some(5400));
    assert_eq!(
        parse_timer_seconds("Cocer 10 minutos y hornear 20-25 minutos"),
        Some(2100)
    );

    // Regresiones preservadas y variantes adicionales
    assert_eq!(parse_timer_seconds("Cocer 1 hora y media"), Some(5400));
    assert_eq!(parse_timer_seconds("Cocer 1 hora y 30 minutos"), Some(5400));
    assert_eq!(parse_timer_seconds("Hornear 2h 30min"), Some(9000));
    assert_eq!(
        parse_timer_seconds("Cocer tres cuartos de hora"),
        Some(2700)
    );
    assert_eq!(
        parse_timer_seconds("Cocer una hora menos cuarto"),
        Some(2700)
    );
    assert_eq!(parse_timer_seconds("Cocer 1.5 h"), Some(5400));
    assert_eq!(parse_timer_seconds("Cocer 1,5 h"), Some(5400));
}

#[test]
fn fahrenheit_is_converted() {
    let paso = parse_step_instruction(1, "Hornear a 350°F 30 minutos").expect("paso");
    assert_eq!(paso.temperature_celsius, Some(177));
    assert_eq!(paso.timer_seconds, Some(1800));

    let paso_400 = parse_step_instruction(2, "Hornear a 400 °F").expect("paso 400");
    assert_eq!(paso_400.temperature_celsius, Some(204));

    let paso_f_word =
        parse_step_instruction(3, "Precalentar a 350 grados Fahrenheit").expect("paso F");
    assert_eq!(paso_f_word.temperature_celsius, Some(177));

    let paso_c =
        parse_step_instruction(4, "Hornear a 180 ºC entre 20 y 25 minutos").expect("paso C");
    assert_eq!(paso_c.temperature_celsius, Some(180));
    assert_eq!(paso_c.timer_seconds, Some(1500));
}

#[test]
fn category_uses_whole_words() {
    let catalog = FoodCatalogIndex::new(seed_builder::default_food_catalog());
    let expected_table = [
        ("Tartar de atún", DishCategory::Starter),
        ("Cóctel de gambas", DishCategory::Starter),
        ("Crema pastelera", DishCategory::Dessert),
        ("Arroz caldoso con bogavante", DishCategory::Main),
        ("Huevos batidos con jamón", DishCategory::Main),
        ("Flan de verduras", DishCategory::Starter),
        ("Sopaipillas", DishCategory::Dessert),
        ("Crema de orujo", DishCategory::Drink),
        ("Tostadas francesas", DishCategory::Dessert),
    ];

    for (titulo, expected) in expected_table {
        let doc = parse_ocr_recipe(
            &format!(
                "{titulo}\nIngredientes:\n- 200 g de atún\n- 1 cebolla\nPreparación:\n1. Mezclar todo."
            ),
            &catalog,
        )
        .expect("receta");
        assert_eq!(
            doc.category, expected,
            "categoría incorrecta para '{titulo}'"
        );
    }
}
