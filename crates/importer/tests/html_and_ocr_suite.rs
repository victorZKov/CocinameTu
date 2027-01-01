use recetario_db::{Database, SaveRecipeInput};
use recetario_domain::{DishCategory, ScalingMode};
use recetario_heuristic_nlp::parse_ocr_recipe;
use recetario_importer::{
    clean_raw_ocr_text, import_recipe_from_html, parse_iso8601_duration,
    reassemble_spatial_ocr_blocks, ImporterError, OcrTextBlock,
};
use recetario_nutrition::{analyze_recipe_nutrition, FoodCatalogIndex};
use seed_builder::default_food_catalog;

#[test]
fn parses_yoast_wp_recipe_maker_graph_with_howto_sections_and_entities() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let html = r#"
    <!DOCTYPE html>
    <html lang="es">
    <head>
      <title>Salmorejo cordobés tradicional - Cocina de Casa</title>
      <script type="application/ld+json">
      {
        "@context": "https://schema.org",
        "@graph": [
          {
            "@type": "WebSite",
            "name": "Cocina Tradicional"
          },
          {
            "@type": "BreadcrumbList",
            "itemListElement": []
          },
          {
            "@type": "Recipe",
            "name": "Salmorejo cordob&eacute;s de la abuela",
            "description": "El cl&aacute;sico salmorejo cremoso con jam&oacute;n ib&eacute;rico y huevo duro.",
            "recipeYield": ["4", "4 raciones"],
            "prepTime": "PT15M",
            "cookTime": "PT0M",
            "totalTime": "PT15M",
            "recipeCategory": "Sopas y cremas frías",
            "recipeIngredient": [
              "1 kg de tomates maduros",
              "200 g de pan del d&iacute;a anterior",
              "1 diente de ajo",
              "100 ml de AOVE",
              "1 cdta de sal",
              "2 huevos",
              "80 g de jam&oacute;n ib&eacute;rico"
            ],
            "recipeInstructions": [
              {
                "@type": "HowToSection",
                "name": "Base de tomate y pan",
                "itemListElement": [
                  {
                    "@type": "HowToStep",
                    "text": "Lavar y triturar los tomates; dejar empapar el pan troceado durante 10 min."
                  }
                ]
              },
              {
                "@type": "HowToSection",
                "name": "Emulsión y acabado",
                "itemListElement": [
                  {
                    "@type": "HowToStep",
                    "text": "Añadir el ajo y la sal y emulsionar vertiendo el AOVE en hilo durante 3 minutos."
                  },
                  {
                    "@type": "HowToStep",
                    "text": "Cocer los huevos 10 minutos y servir frío coronado con huevo picado y jamón."
                  }
                ]
              }
            ]
          }
        ]
      }
      </script>
    </head>
    <body><h1>Salmorejo</h1></body>
    </html>
    "#;

    let doc = import_recipe_from_html(html, &catalog).expect("import graph recipe");
    assert_eq!(doc.validate(), Ok(()));
    assert_eq!(doc.title, "Salmorejo cordobés de la abuela");
    assert_eq!(doc.servings_base, 4);
    assert_eq!(doc.prep_minutes, 15);
    assert_eq!(doc.category, DishCategory::Soup);
    assert_eq!(doc.ingredients.len(), 7);
    assert_eq!(doc.steps.len(), 3);
    assert_eq!(doc.steps[0].timer_seconds, Some(600));
    assert_eq!(doc.steps[1].timer_seconds, Some(180));

    let report = analyze_recipe_nutrition(&doc, &catalog).expect("nutrition");
    assert_eq!(report.confidence_coverage, 100.0);
    assert_eq!(
        report.allergens,
        vec!["egg".to_string(), "gluten".to_string()]
    );
}

#[test]
fn parses_json_ld_array_with_multiple_types_cdata_and_string_steps() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let html = r#"
    <html>
    <head>
      <script type="application/ld+json">
      {"@context":"https://schema.org","@type":"Organization","name":"Blog"}
      </script>
      <script type="application/ld+json">
      <!--
      [
        {
          "@context": "https://schema.org",
          "@type": ["NewsArticle", "https://schema.org/Recipe"],
          "headline": "Tarta de queso cremosa al horno",
          "recipeYield": 8,
          "prepTime": "PT10M",
          "cookTime": "PT40M",
          "recipeCategory": "Dessert",
          "recipeIngredient": [
            "500 g de queso crema",
            "4 huevos L",
            "250 ml de nata para montar",
            "180 g de azúcar",
            "1 cda de harina de trigo",
            "1 pizca de sal"
          ],
          "recipeInstructions": [
            "Precalentar el horno y batir el queso crema con el azúcar y los huevos.",
            "Incorporar la nata y la cucharada de harina sin sobrebatir.",
            "Hornear 40 minutos a 200&deg;C y dejar templar con la puerta entreabierta."
          ]
        }
      ]
      -->
      </script>
    </head>
    <body></body>
    </html>
    "#;

    let doc = import_recipe_from_html(html, &catalog).expect("import array recipe");
    assert_eq!(doc.title, "Tarta de queso cremosa al horno");
    assert_eq!(doc.servings_base, 8);
    assert_eq!(doc.prep_minutes, 10);
    assert_eq!(doc.cook_minutes, 40);
    assert_eq!(doc.category, DishCategory::Dessert);
    assert_eq!(doc.steps[2].timer_seconds, Some(2400));
    assert_eq!(doc.steps[2].temperature_celsius, Some(200));

    let sal = doc
        .ingredients
        .iter()
        .find(|i| i.canonical_food_id.as_deref() == Some("sal"))
        .expect("sal");
    assert_eq!(sal.scaling_mode, ScalingMode::SublinearSpice);
}

#[test]
fn parses_main_entity_with_inline_html_list_instructions_and_rejects_non_recipes() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let html = r#"
    <html><body>
      <script type="application/ld+json">
      {
        "@context": "http://schema.org",
        "@type": "WebPage",
        "mainEntity": {
          "@type": "Recipe",
          "name": "Pollo al ajillo tradicional",
          "recipeYield": "4 comensales",
          "totalTime": "PT35M",
          "ingredients": [
            "800 g de pollo en trozos",
            "8 dientes de ajo",
            "1 hoja de laurel",
            "1/2 vaso de vino blanco",
            "4 cdas de AOVE",
            "Sal y pimienta al gusto"
          ],
          "recipeInstructions": "<ol><li>Salpimentar el pollo y dorarlo con los ajos y el laurel en AOVE durante 15 min.</li><li>Regar con el vino blanco y reducir a fuego medio 10 minutos.</li></ol>"
        }
      }
      </script>
    </body></html>
    "#;

    let doc = import_recipe_from_html(html, &catalog).expect("import mainEntity");
    assert_eq!(doc.title, "Pollo al ajillo tradicional");
    assert_eq!(doc.cook_minutes, 35);
    assert_eq!(doc.category, DishCategory::Main);
    assert_eq!(doc.ingredients.len(), 7); // "Sal y pimienta" se desdobla en 2
    assert_eq!(doc.steps.len(), 2);
    assert_eq!(doc.steps[0].timer_seconds, Some(900));

    // HTML sin schema.org/Recipe
    let non_recipe_html = r#"<html><head><script type="application/ld+json">{"@type":"Article","name":"Noticia"}</script></head></html>"#;
    assert_eq!(
        import_recipe_from_html(non_recipe_html, &catalog),
        Err(ImporterError::RecipeSchemaNotFound)
    );
    assert_eq!(
        import_recipe_from_html("   ", &catalog),
        Err(ImporterError::EmptyHtml)
    );

    assert_eq!(parse_iso8601_duration("PT1H30M"), Some(90));
    assert_eq!(parse_iso8601_duration("P0DT0H25M0S"), Some(25));
}

#[test]
fn iso8601_long_durations_stay_within_total_limit() {
    let catalog = FoodCatalogIndex::new(vec![]);
    let html = r#"<html><head><script type="application/ld+json">
    {"@context":"https://schema.org","@type":"Recipe","name":"Jamón curado",
     "prepTime":"P60D","cookTime":"P60D","recipeYield":"4",
     "recipeIngredient":["1 pierna de cerdo"],
     "recipeInstructions":[{"@type":"HowToStep","text":"Curar en sal."}]}
    </script></head><body></body></html>"#;
    let doc = import_recipe_from_html(html, &catalog).expect("importa la receta de curado largo");
    assert_eq!(doc.validate(), Ok(()));
    assert_eq!(
        u32::from(doc.prep_minutes) + u32::from(doc.cook_minutes),
        65_535
    );

    // Un tiempo largo y otro corto: se conserva el corto y se reduce el largo.
    let html_mixed = html.replace(r#""cookTime":"P60D""#, r#""cookTime":"PT10M""#);
    let doc = import_recipe_from_html(&html_mixed, &catalog).expect("importa tiempos mixtos");
    assert_eq!(doc.validate(), Ok(()));
    assert_eq!(doc.prep_minutes, 65_525);
    assert_eq!(doc.cook_minutes, 10);

    // La receta importada se guarda y el listado sigue funcionando.
    let mut db = Database::open_in_memory().expect("base en memoria");
    db.save_recipe(&SaveRecipeInput::from_doc(doc))
        .expect("guarda la receta importada");
    let listed = db.list_active_recipes().expect("lista las recetas");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].total_minutes, 65_535);

    // Un curado de 30 días cabe entero.
    let html_30_days = html
        .replace(r#""prepTime":"P60D""#, r#""prepTime":"P30D""#)
        .replace(r#""cookTime":"P60D""#, r#""cookTime":"PT10M""#);
    let doc = import_recipe_from_html(&html_30_days, &catalog).expect("importa 30 días");
    assert_eq!(doc.prep_minutes, 43_200);
    assert_eq!(doc.cook_minutes, 10);
}

#[test]
fn cleans_two_column_spatial_ocr_blocks_and_repairs_hyphens_and_digit_glitches() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());

    // Simular escaneo de libro a 2 columnas: ingredientes a la izquierda (x=20) y pasos a la derecha (x=340) a la misma altura y
    let blocks = vec![
        OcrTextBlock {
            text: "Pág. 42".to_string(),
            x: 20.0,
            y: 5.0,
            width: 560.0,
            height: 15.0,
        },
        OcrTextBlock {
            text: "Magdalenas caseras de pueblo (6 personas)".to_string(),
            x: 20.0,
            y: 30.0,
            width: 540.0,
            height: 28.0,
        },
        // Fila y=80: columna izquierda y columna derecha a la vez
        OcrTextBlock {
            text: "Preparación:".to_string(),
            x: 340.0,
            y: 80.0,
            width: 220.0,
            height: 20.0,
        },
        OcrTextBlock {
            text: "Ingredientes:".to_string(),
            x: 20.0,
            y: 80.0,
            width: 200.0,
            height: 20.0,
        },
        // Fila y=110
        OcrTextBlock {
            text: "1. Batir los huevos con el azúcar y la leche.".to_string(),
            x: 340.0,
            y: 110.0,
            width: 230.0,
            height: 30.0,
        },
        OcrTextBlock {
            text: "- 3 huevos\n- 25Og de harina de trigo".to_string(),
            x: 20.0,
            y: 110.0,
            width: 220.0,
            height: 40.0,
        },
        // Fila y=160 con corte de sílaba por guion y errores OCR l/2 y 18OºC
        OcrTextBlock {
            text: "2. Añadir harina, AOVE y levadura y hornear 18 min a 18OºC.".to_string(),
            x: 340.0,
            y: 160.0,
            width: 230.0,
            height: 40.0,
        },
        OcrTextBlock {
            text: "- l/2 vaso de leche\n- 15O g de azúcar\n- 3 cucha-\nradas de AOVE\n- 1 sobre de levadura química".to_string(),
            x: 20.0,
            y: 160.0,
            width: 220.0,
            height: 80.0,
        },
    ];

    let clean_text = reassemble_spatial_ocr_blocks(&blocks);
    assert!(!clean_text.contains("Pág. 42"));
    assert!(clean_text.contains("250 g de harina"));
    assert!(clean_text.contains("1/2 vaso de leche"));
    assert!(clean_text.contains("3 cucharadas de AOVE"));
    assert!(clean_text.contains("180ºC"));

    // Verificar orden de columnas: Ingredientes completo antes de Preparación
    let ing_pos = clean_text.find("Ingredientes:").expect("ing header");
    let prep_pos = clean_text.find("Preparación:").expect("prep header");
    let lev_pos = clean_text.find("levadura química").expect("last ing");
    assert!(ing_pos < lev_pos && lev_pos < prep_pos);

    // Estructura limpia lista para heuristic-nlp
    let doc = parse_ocr_recipe(&clean_raw_ocr_text(&clean_text), &catalog).expect("ocr to doc");
    assert_eq!(doc.category, DishCategory::Dessert);
    assert_eq!(doc.ingredients.len(), 6);
    assert_eq!(doc.steps.len(), 2);
    assert_eq!(doc.steps[1].timer_seconds, Some(1080));
    assert_eq!(doc.steps[1].temperature_celsius, Some(180));
}

#[test]
fn total_time_is_respected() {
    const HTML_TOTAL: &str = r#"<html><head><script type="application/ld+json">{"@context":"https://schema.org","@type":"Recipe","name":"Ensalada rápida","totalTime":"PT30M","recipeYield":"4","recipeIngredient":["2 tomates","1 cebolla","1 pepino","1 pimiento verde","100 g de atún","2 huevos","1 lechuga","50 g de aceitunas","1 chorrito de aceite","1 pizca de sal","1 zanahoria","1 aguacate"],"recipeInstructions":[{"@type":"HowToStep","text":"Cortar todo y mezclar."}]}</script></head></html>"#;

    let catalog = FoodCatalogIndex::new(default_food_catalog());

    let doc = import_recipe_from_html(HTML_TOTAL, &catalog).expect("importar");
    assert_eq!(doc.prep_minutes + doc.cook_minutes, 30);

    let con_coccion = HTML_TOTAL.replace(
        r#""totalTime":"PT30M""#,
        r#""totalTime":"PT30M","cookTime":"PT10M""#,
    );
    let doc = import_recipe_from_html(&con_coccion, &catalog).expect("importar");
    assert_eq!((doc.prep_minutes, doc.cook_minutes), (20, 10));

    let con_preparacion = HTML_TOTAL.replace(
        r#""totalTime":"PT30M""#,
        r#""totalTime":"PT30M","prepTime":"PT12M""#,
    );
    let doc = import_recipe_from_html(&con_preparacion, &catalog).expect("importar");
    assert_eq!((doc.prep_minutes, doc.cook_minutes), (12, 18));

    let ambos_sin_total = HTML_TOTAL.replace(
        r#""totalTime":"PT30M""#,
        r#""prepTime":"PT15M","cookTime":"PT25M""#,
    );
    let doc = import_recipe_from_html(&ambos_sin_total, &catalog).expect("importar");
    assert_eq!((doc.prep_minutes, doc.cook_minutes), (15, 25));

    let sin_tiempos = HTML_TOTAL.replace(r#""totalTime":"PT30M","#, "");
    let doc = import_recipe_from_html(&sin_tiempos, &catalog).expect("importar");
    assert_eq!(doc.total_minutes(), 0, "la página no dice cuánto se tarda");
}

#[test]
fn huge_step_timers_do_not_overflow_on_ocr_clean_or_html_import() {
    let catalog = FoodCatalogIndex::new(default_food_catalog());
    let raw_ocr = "Jamón curado\nIngredientes:\n- 1 kg de sal\nPreparación:\n1. Dejar curar 700000 horas.\n2. Dejar secar 700000 horas.";
    let cleaned = clean_raw_ocr_text(raw_ocr);
    let doc_ocr = parse_ocr_recipe(&cleaned, &catalog).expect("parse cleaned ocr");
    assert_eq!(doc_ocr.steps.len(), 2);

    let html = r#"<html><head><script type="application/ld+json">{"@context":"https://schema.org","@type":"Recipe","name":"Jamón curado","recipeYield":"4","recipeIngredient":["1 kg de sal"],"recipeInstructions":[{"@type":"HowToStep","text":"Dejar curar 700000 horas."},{"@type":"HowToStep","text":"Dejar secar 700000 horas."}]}</script></head></html>"#;
    let doc_html = import_recipe_from_html(html, &catalog).expect("import huge timer html");
    assert_eq!(doc_html.steps.len(), 2);
}
