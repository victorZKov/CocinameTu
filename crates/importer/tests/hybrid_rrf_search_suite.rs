use std::path::PathBuf;
use std::time::Instant;

use recetario_db::{Database, SaveRecipeInput};
use recetario_domain::{DishCategory, ExtractionEngine, SourceType};
use recetario_heuristic_nlp::parse_ocr_recipe;
use recetario_importer::import_recipe_from_html;
use recetario_local_embed::{LocalEmbedder, TextEmbedder};
use recetario_nutrition::{analyze_recipe_nutrition, FoodCatalogIndex};

fn workspace_seed_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("assets")
        .join("nutrition_seed.sqlite")
}

#[allow(clippy::too_many_lines)]
fn seed_corpus_recipes(db: &mut Database, catalog: &FoodCatalogIndex, embedder: &LocalEmbedder) {
    let ocr_corpus = [
        // 1. Lentejas estofadas (guiso caliente de cuchara, sin gluten, sin lactosa)
        "
        Lentejas estofadas de invierno (4 personas)
        Ingredientes:
        - 350 g de lentejas pardinas
        - 2 zanahorias
        - 1 patata
        - 1 cebolla
        - 100 g de chorizo
        - 1 cdta de pimentón dulce
        - 2 cdas de AOVE
        - 1,2 l de agua
        - 1 pizca de sal
        Preparación:
        1. Sofreír cebolla y zanahoria con el AOVE 8 min.
        2. Añadir chorizo, pimentón, lentejas, patata y agua y cocer a fuego lento 40 minutos.
        ",
        // 2. Fabada asturiana (guiso caliente contundente)
        "
        Fabada asturiana tradicional (6 personas)
        Ingredientes:
        - 500 g de fabes
        - 2 chorizos
        - 2 morcillas
        - 120 g de panceta
        - 1 cebolla
        - 1,5 l de agua
        - 1 pizca de sal
        Preparación:
        1. Cubrir las fabes y el compango con agua fría y hervir suavemente 1 hora y media.
        ",
        // 3. Crema caliente de calabaza (sopa reconfortante)
        "
        Crema reconfortante de calabaza y puerro (4 personas)
        Ingredientes:
        - 600 g de calabaza
        - 2 zanahorias
        - 1 puerro
        - 500 ml de caldo de verduras
        - 2 cdas de AOVE
        - 1 pizca de sal
        Preparación:
        1. Rehogar el puerro, añadir la calabaza, zanahoria y caldo y hervir 25 minutos; triturar caliente.
        ",
        // 4. Marmitako de bonito (guiso marinero caliente sin chorizo)
        "
        Marmitako marinero de bonito (4 personas)
        Ingredientes:
        - 500 g de bonito del norte
        - 3 patatas
        - 1 pimiento verde
        - 1 cebolla
        - 700 ml de fumet
        - 2 cdas de AOVE
        - 1 pizca de sal
        Preparación:
        1. Pochar verdura y patatas chascadas, cubrir con fumet y cocer media hora; añadir bonito 3 min.
        ",
        // 5. Merluza rápida con verdura y guindilla (< 25 min, pescado + verdura + picante, sin gluten, sin lactosa)
        "
        Salteado ligero de merluza y espárragos con guindilla (2 personas)
        Ingredientes:
        - 2 lomos de merluza
        - 10 espárragos trigueros
        - 1 calabacín
        - 2 dientes de ajo
        - 1 guindilla
        - 2 cdas de AOVE
        - 1 pizca de sal
        Preparación:
        1. Saltear los ajos, la guindilla y la verdura troceada 6 min.
        2. Añadir la merluza a la plancha y cocinar 6 minutos más.
        ",
        // 6. Bacalao al pil-pil lento (> 25 min, pescado + picante)
        "
        Bacalao confitado lento con guindilla (4 personas)
        Ingredientes:
        - 4 lomos de bacalao
        - 5 dientes de ajo
        - 2 guindillas
        - 200 ml de AOVE
        Preparación:
        1. Confitar lentamente los ajos, guindillas y el bacalao durante 35 min a 110ºC.
        ",
        // 7. Natillas rápidas sin gluten (< 40 min, postre sin gluten)
        "
        Natillas caseras de canela (4 personas)
        Ingredientes:
        - 500 ml de leche entera
        - 4 yemas de huevo
        - 70 g de azúcar
        - 1 cda de maicena
        - 1 rama de canela
        Preparación:
        1. Infusionar la leche con canela 8 min y espesar con yemas, azúcar y maicena durante 7 min a 82ºC.
        ",
        // 8. Bizcocho de yogur (postre CON gluten, ~40 min)
        "
        Bizcocho esponjoso de yogur y limón (6 personas)
        Ingredientes:
        - 3 huevos
        - 1 yogur natural
        - 250 g de harina de trigo
        - 150 g de azúcar
        - 1 sobre de levadura química
        - 2 cdas de AOVE
        Preparación:
        1. Mezclar ingredientes y hornear 25 min a 180ºC.
        ",
        // 9. Sangría fría de verano (bebida fría)
        "
        Sangría refrescante de verano (6 personas)
        Ingredientes:
        - 750 ml de vino tinto
        - 2 naranjas
        - 1 limón
        - 2 melocotones
        - 2 cdas de azúcar
        Preparación:
        1. Mezclar la fruta troceada con el vino y enfriar en nevera 1 hora.
        ",
    ];

    for raw in ocr_corpus {
        let doc = parse_ocr_recipe(raw, catalog).expect("parse corpus recipe");
        let nutrition = analyze_recipe_nutrition(&doc, catalog).expect("nutrition");
        let vec = embedder.embed_recipe(&doc).expect("embed recipe");

        let mut input = SaveRecipeInput::from_doc(doc);
        input.source_type = SourceType::OcrPhoto;
        input.extraction_engine = ExtractionEngine::RustHeuristic;
        input.dietary_flags = nutrition.dietary_flags;
        db.save_recipe_with_embedding(&input, &vec)
            .expect("save with embedding");
    }

    // 10. Receta adicional importada desde HTML schema.org/Recipe (Gazpacho frío)
    let gazpacho_html = r#"
    <html><head><script type="application/ld+json">
    {
      "@context": "https://schema.org",
      "@type": "Recipe",
      "name": "Gazpacho andaluz muy frío",
      "recipeYield": "4 raciones",
      "prepTime": "PT15M",
      "recipeCategory": "Sopa fría",
      "recipeIngredient": [
        "1 kg de tomates maduros",
        "1 pepino",
        "1 pimiento verde",
        "1 diente de ajo",
        "80 ml de AOVE",
        "2 cdas de vinagre de Jerez",
        "1 cdta de sal"
      ],
      "recipeInstructions": ["Triturar todas las hortalizas con el AOVE y servir muy frío."]
    }
    </script></head></html>
    "#;
    let gazpacho_doc = import_recipe_from_html(gazpacho_html, catalog).expect("gazpacho html");
    let gazpacho_nut = analyze_recipe_nutrition(&gazpacho_doc, catalog).expect("gazpacho nut");
    let gazpacho_vec = embedder.embed_recipe(&gazpacho_doc).expect("gazpacho vec");
    let mut gazpacho_in = SaveRecipeInput::from_doc(gazpacho_doc);
    gazpacho_in.source_type = SourceType::Url;
    gazpacho_in.extraction_engine = ExtractionEngine::SchemaOrg;
    gazpacho_in.dietary_flags = gazpacho_nut.dietary_flags;
    db.save_recipe_with_embedding(&gazpacho_in, &gazpacho_vec)
        .expect("save gazpacho");
}

#[test]
fn concept_cluster_rainy_day_query_finds_warm_stews_and_soups_without_word_overlap() {
    let mut db = Database::open_in_memory().expect("db");
    db.import_seed_from_sqlite(workspace_seed_path())
        .expect("seed");
    let catalog = FoodCatalogIndex::new(db.list_food_catalog().expect("catalog"));
    let embedder = LocalEmbedder::deterministic_offline().expect("offline embedder");

    seed_corpus_recipes(&mut db, &catalog, &embedder);

    let query = "algo caliente para un día de lluvia";

    // Confirmar que ninguna receta contiene literalmente "lluvia" ni "día"
    let pure_fts_and = db.search_recipes_fts(query, 5).expect("pure fts");
    assert!(
        pure_fts_and.is_empty(),
        "FTS estricto no debería coincidir literalmente con 'día de lluvia'"
    );

    let q_vec = embedder.embed_query(query).expect("embed query");
    let (_extracted, hits) = db
        .search_recipes_hybrid_rrf(query, Some(&q_vec), 4)
        .expect("hybrid rrf");

    assert_eq!(hits.len(), 4);

    // Los primeros resultados deben ser guisos calientes o cremas reconfortantes, nunca sangría ni bizcocho
    let warm_titles = ["Lentejas", "Fabada", "Crema", "Marmitako"];
    let top_two_are_warm = hits
        .iter()
        .take(2)
        .all(|h| warm_titles.iter().any(|w| h.title.contains(w)));
    assert!(
        top_two_are_warm,
        "se esperaban guisos/cremas calientes en el top-2 para '{query}', recibido: {hits:?}"
    );
    assert!(
        !hits
            .iter()
            .take(3)
            .any(|h| h.title.contains("Sangría") || h.title.contains("Bizcocho")),
        "no deben aparecer bebidas frías ni repostería en el top-3 de día de lluvia: {hits:?}"
    );
}

#[test]
#[ignore = "medición de latencia con reloj real dependiente de carga; ejecutar con: cargo test -p recetario-importer --test hybrid_rrf_search_suite hybrid_search_latency_budget -- --ignored --nocapture"]
fn hybrid_search_latency_budget() {
    let mut db = Database::open_in_memory().expect("db");
    db.import_seed_from_sqlite(workspace_seed_path())
        .expect("seed");
    let catalog = FoodCatalogIndex::new(db.list_food_catalog().expect("catalog"));
    let embedder = LocalEmbedder::deterministic_offline().expect("offline embedder");

    seed_corpus_recipes(&mut db, &catalog, &embedder);

    let query = "algo caliente para un día de lluvia";
    let start = Instant::now();
    let q_vec = embedder.embed_query(query).expect("embed query");
    let (_extracted, hits) = db
        .search_recipes_hybrid_rrf(query, Some(&q_vec), 4)
        .expect("hybrid rrf");
    let elapsed = start.elapsed();

    assert_eq!(hits.len(), 4);
    assert!(
        elapsed.as_millis() < 50,
        "la búsqueda semántica RRF tardó {} ms (objetivo SPEC.md en máquina sin carga: < 50 ms)",
        elapsed.as_millis()
    );
}

#[test]
fn hybrid_rrf_enforces_natural_language_time_spicy_category_and_dietary_filters() {
    let mut db = Database::open_in_memory().expect("db");
    db.import_seed_from_sqlite(workspace_seed_path())
        .expect("seed");
    let catalog = FoodCatalogIndex::new(db.list_food_catalog().expect("catalog"));
    let embedder = LocalEmbedder::deterministic_offline().expect("offline embedder");

    seed_corpus_recipes(&mut db, &catalog, &embedder);

    // 1. Consulta exacta de SPEC.md §6.3:
    // "cena ligera con pescado o verdura en menos de 25 minutos con toque picante"
    let spec_query = "cena ligera con pescado o verdura en menos de 25 minutos con toque picante";
    let q_vec = embedder.embed_query(spec_query).expect("embed");
    let (extracted, hits) = db
        .search_recipes_hybrid_rrf(spec_query, Some(&q_vec), 5)
        .expect("hybrid spec query");

    assert_eq!(extracted.filters.max_total_minutes, Some(25));
    assert_eq!(extracted.filters.min_spicy, Some(2));
    assert!(
        !hits.is_empty(),
        "debe encontrar el salteado de merluza picante rápido"
    );
    for h in &hits {
        assert!(
            h.total_minutes <= 25,
            "violación de filtro total_minutes <= 25 en '{}': {} min",
            h.title,
            h.total_minutes
        );
    }
    assert!(
        hits[0].title.contains("merluza"),
        "el primer resultado debe ser el salteado rápido de merluza con guindilla, recibido: {:?}",
        hits[0]
    );
    // El bacalao lento (35+ min) debe haber quedado filtrado por tiempo máximo
    assert!(!hits.iter().any(|h| h.title.contains("Bacalao")));

    // 2. Filtro de categoría + exclusión de alérgeno ("postre sin gluten en menos de 40 minutos")
    let gf_dessert_q = "postre sin gluten en menos de 40 minutos";
    let gf_vec = embedder.embed_query(gf_dessert_q).expect("embed gf");
    let (gf_ext, gf_hits) = db
        .search_recipes_hybrid_rrf(gf_dessert_q, Some(&gf_vec), 5)
        .expect("gf search");

    assert_eq!(gf_ext.filters.category, Some(DishCategory::Dessert));
    assert!(gf_ext
        .filters
        .required_dietary_flags
        .contains(&"gluten_free".to_string()));
    assert_eq!(gf_hits.len(), 1);
    assert!(
        gf_hits[0].title.contains("Natillas"),
        "solo las Natillas con maicena son postre sin gluten <= 40 min, recibido: {gf_hits:?}"
    );

    // 3. Exclusión explícita de ingrediente ("guiso caliente sin chorizo")
    let no_chorizo_q = "guiso caliente sin chorizo";
    let nc_vec = embedder.embed_query(no_chorizo_q).expect("embed nc");
    let (nc_ext, nc_hits) = db
        .search_recipes_hybrid_rrf(no_chorizo_q, Some(&nc_vec), 5)
        .expect("no chorizo search");

    assert!(nc_ext
        .filters
        .excluded_ingredient_terms
        .contains(&"chorizo".to_string()));
    assert!(!nc_hits.is_empty());
    assert!(
        !nc_hits
            .iter()
            .any(|h| h.title.contains("Lentejas") || h.title.contains("Fabada")),
        "Lentejas y Fabada contienen chorizo y deben quedar excluidas: {nc_hits:?}"
    );

    // 4. Sinergia RRF (coincidencia simultánea FTS5 + Vector) y limpieza al hacer soft_delete
    let hybrid_q = "gazpacho andaluz fresco de tomate";
    let hy_vec = embedder.embed_query(hybrid_q).expect("embed gazpacho");
    let (_, hy_hits) = db
        .search_recipes_hybrid_rrf(hybrid_q, Some(&hy_vec), 3)
        .expect("hybrid gazpacho");
    assert!(!hy_hits.is_empty());
    assert!(hy_hits[0].title.contains("Gazpacho"));
    assert!(hy_hits[0].fts_rank.is_some() && hy_hits[0].vec_rank.is_some());

    let gazpacho_id = hy_hits[0].recipe_id.clone();
    assert!(db.soft_delete_recipe(&gazpacho_id, None).expect("delete"));
    assert!(db
        .get_recipe_embedding(&gazpacho_id)
        .expect("check vec deleted")
        .is_none());
}
