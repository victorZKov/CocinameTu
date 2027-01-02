use recetario_book_engine::{
    compile_book_pdfs, compute_effective_dpi, inspect_image_dimensions, BindingType,
    BookPhotoAsset, BookProjectSpec, BookTemplateStyle, CuratableRecipe, PhotoLayoutMode, TrimSize,
    BLEED_MM, MIN_PRINT_DPI, MM_PER_INCH,
};
use recetario_domain::{
    new_uuid_v7, BookChapterPlan, BookOutline, Difficulty, DishCategory, FlavorProfile,
    IngredientItem, LocalAiCapability, LocalAiError, OnDeviceAssistant, RecipeDocV1, ScalingMode,
    StepItem,
};

/// PNG 1x1 blanco válido en bytes para pruebas de incrustación real de imagen en Typst.
const TINY_VALID_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xFF, 0xFF, 0x3F,
    0x00, 0x05, 0xFE, 0x02, 0xFE, 0xDC, 0xCC, 0x59, 0xE7, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// Extrae el primer `/MediaBox [0 0 W H]` (o `[x0 y0 x1 y1]`) de un PDF generado y devuelve `(width_mm, height_mm)`.
fn extract_first_pdf_mediabox_mm(pdf_bytes: &[u8]) -> Option<(f64, f64)> {
    let lossy = String::from_utf8_lossy(pdf_bytes);
    let marker = "/MediaBox";
    let start = lossy.find(marker)? + marker.len();
    let tail = &lossy[start..];
    let open = tail.find('[')? + 1;
    let close = tail[open..].find(']')? + open;
    let nums: Vec<f64> = tail[open..close]
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok())
        .collect();
    if nums.len() == 4 {
        let width_pt = nums[2] - nums[0];
        let height_pt = nums[3] - nums[1];
        let pt_to_mm = MM_PER_INCH / 72.0;
        Some((width_pt * pt_to_mm, height_pt * pt_to_mm))
    } else {
        None
    }
}

type RecipeFixtureSpec<'a> = (
    &'a str,
    DishCategory,
    Difficulty,
    u16,
    u16,
    Option<&'a str>,
    &'a [(&'a str, &'a str)],
);

fn build_fifteen_varied_spanish_recipes() -> Vec<CuratableRecipe> {
    let catalog: &[RecipeFixtureSpec<'_>] = &[
        (
            "Salmorejo Cordobés de la Abuela Carmen",
            DishCategory::Starter,
            Difficulty::Easy,
            15,
            0,
            Some("Emulsionar el AOVE a hilo muy fino al final para que quede cremoso sin nata."),
            &[
                ("tomate_pera", "1 kg de tomates pera maduros"),
                ("pan_hogaza", "200 g de pan de telera o hogaza"),
                ("aceite_oliva_virgen_extra", "120 ml de aceite de oliva virgen extra"),
                ("ajo", "1 diente de ajo sin germen"),
            ],
        ),
        (
            "Croquetas Caseras de Jamón Ibérico",
            DishCategory::Starter,
            Difficulty::Medium,
            35,
            25,
            Some("Tostar la harina 4 minutos en mantequilla y AOVE antes de verter la leche caliente."),
            &[
                ("leche_entera", "800 ml de leche entera"),
                ("harina_trigo", "90 g de harina de trigo"),
                ("jamon_iberico", "180 g de jamón ibérico picado"),
                ("aceite_oliva_virgen_extra", "400 ml de aceite de oliva para freír"),
            ],
        ),
        (
            "Tortilla de Patatas Jugosa con Cebolla",
            DishCategory::Starter,
            Difficulty::Medium,
            15,
            25,
            Some("Confitar la patata con la cebolla a fuego suave y dejar reposar en el huevo 10 min."),
            &[
                ("patata", "700 g de patatas monalisa"),
                ("huevo", "6 huevos camperos M"),
                ("cebolla", "1 cebolla dulce"),
                ("aceite_oliva_virgen_extra", "250 ml de aceite de oliva virgen extra"),
            ],
        ),
        (
            "Lentejas Estofadas con Verduras de Temporada",
            DishCategory::Soup,
            Difficulty::Easy,
            15,
            45,
            Some("Un chorrito de vinagre de Jerez al servir levanta todo el sabor del guiso."),
            &[
                ("lenteja_pardina", "320 g de lentejas pardinas"),
                ("zanahoria", "2 zanahorias"),
                ("puerro", "1 puerro limpio"),
                ("pimenton_dulce", "1 cucharadita de pimentón de la Vera"),
            ],
        ),
        (
            "Fabada Asturiana de Domingo",
            DishCategory::Soup,
            Difficulty::Medium,
            20,
            130,
            Some("Asustar las fabes tres veces con agua fría para que la piel nunca se rompa."),
            &[
                ("alubia_blanca", "500 g de fabes de la granja"),
                ("chorizo", "2 chorizos asturianos"),
                ("azafran", "1 pizca de hebras de azafrán"),
                ("aceite_oliva_virgen_extra", "2 cucharadas de AOVE"),
            ],
        ),
        (
            "Sopa Castellana de Ajo y Pan Tostado",
            DishCategory::Soup,
            Difficulty::Easy,
            10,
            20,
            None,
            &[
                ("pan_hogaza", "180 g de pan del día anterior"),
                ("ajo", "5 dientes de ajo laminados"),
                ("huevo", "4 huevos"),
                ("pimenton_dulce", "1 cucharadita de pimentón dulce"),
            ],
        ),
        (
            "Paella Valenciana de Pollo y Conejo",
            DishCategory::Main,
            Difficulty::Hard,
            25,
            40,
            Some("No remover jamás el arroz una vez repartido; dejar 2 minutos de fuego vivo para el socarrat."),
            &[
                ("arroz_redondo", "400 g de arroz bomba"),
                ("pollo", "500 g de pollo troceado"),
                ("judia_verde", "200 g de bajoqueta plana"),
                ("azafran", "1 pizca de azafrán tostado"),
            ],
        ),
        (
            "Merluza en Salsa Verde con Almejas",
            DishCategory::Main,
            Difficulty::Medium,
            15,
            18,
            Some("Mover la cazuela en vaivén circular fuera del fuego fuerte para ligar la gelatina."),
            &[
                ("merluza", "4 lomos de merluza fresca"),
                ("almeja", "250 g de almejas finas"),
                ("ajo", "3 dientes de ajo"),
                ("perejil", "1 manojo de perejil fresco"),
            ],
        ),
        (
            "Pollo al Ajillo Tradicional",
            DishCategory::Main,
            Difficulty::Easy,
            10,
            30,
            None,
            &[
                ("pollo", "1 kg de contramuslos de pollo"),
                ("ajo", "1 cabeza de ajos con piel"),
                ("vino_blanco", "120 ml de vino blanco seco"),
                ("aceite_oliva_virgen_extra", "60 ml de aceite de oliva virgen extra"),
            ],
        ),
        (
            "Pisto Manchego Reposado",
            DishCategory::Main,
            Difficulty::Easy,
            20,
            40,
            Some("Cocinar cada hortaliza por orden de dureza y coronar con huevo escalfado."),
            &[
                ("calabacin", "2 calabacines medianos"),
                ("pimiento_rojo", "1 pimiento rojo carnoso"),
                ("pimiento_verde", "2 pimientos verdes"),
                ("tomate_pera", "600 g de tomate rallado"),
            ],
        ),
        (
            "Bacalao al Pil-Pil de la Ría",
            DishCategory::Main,
            Difficulty::Hard,
            15,
            25,
            Some("Templar el aceite con los ajos y ligar con colador suave cuando baje a 65 °C."),
            &[
                ("bacalao", "4 tajadas de bacalao desalado con piel"),
                ("aceite_oliva_virgen_extra", "220 ml de AOVE suave"),
                ("ajo", "4 dientes de ajo"),
                ("guindilla", "1 guindilla seca en aros"),
            ],
        ),
        (
            "Sofrito Madre de Tomate y Cebolla Caramelizada",
            DishCategory::Sauce,
            Difficulty::Easy,
            10,
            55,
            Some("Paciencia sin azúcar añadido: la cebolla suelta su dulzor natural tras 40 minutos."),
            &[
                ("cebolla", "600 g de cebolla picada fina"),
                ("tomate_pera", "800 g de tomate maduro"),
                ("aceite_oliva_virgen_extra", "75 ml de AOVE"),
                ("ajo", "2 dientes de ajo"),
            ],
        ),
        (
            "Tarta de Santiago con Almendra Marcona",
            DishCategory::Dessert,
            Difficulty::Easy,
            15,
            32,
            Some("Rallar corteza de limón recién cogido y espolvorear azúcar glas solo cuando enfríe #100%."),
            &[
                ("almendra_molida", "250 g de almendra Marcona molida"),
                ("azucar", "200 g de azúcar"),
                ("huevo", "4 huevos grandes"),
                ("canela", "1/2 cucharadita de canela"),
            ],
        ),
        (
            "Arroz con Leche Cremoso Asturiano",
            DishCategory::Dessert,
            Difficulty::Medium,
            10,
            50,
            Some("Remover cada 3 minutos para liberar el almidón y quemar una fina capa de azúcar al final."),
            &[
                ("leche_entera", "1 l de leche entera fresca"),
                ("arroz_redondo", "110 g de arroz redondo"),
                ("azucar", "120 g de azúcar"),
                ("canela", "1 rama de canela y piel de limón"),
            ],
        ),
        (
            "Torrijas Melosas de Pan Brioche y Miel",
            DishCategory::Dessert,
            Difficulty::Easy,
            20,
            15,
            None,
            &[
                ("pan_hogaza", "8 rebanadas gruesas de pan especial torrija"),
                ("leche_entera", "600 ml de leche infusionada"),
                ("huevo", "3 huevos batidos"),
                ("miel", "3 cucharadas de miel de romero"),
            ],
        ),
    ];

    catalog
        .iter()
        .enumerate()
        .map(
            |(idx, (title, category, difficulty, prep, cook, note, ings))| {
                let id = format!("receta-libro-{:02}-{}", idx + 1, new_uuid_v7());
                let ingredients = ings
                    .iter()
                    .map(|(food_id, text)| IngredientItem {
                        id: new_uuid_v7(),
                        display_text: (*text).to_string(),
                        canonical_food_id: Some((*food_id).to_string()),
                        quantity_value: Some(100.0),
                        quantity_unit: Some("g".to_string()),
                        normalized_grams: Some(100.0),
                        scaling_mode: ScalingMode::Linear,
                        optional: false,
                    })
                    .collect();

                let doc = RecipeDocV1 {
                    schema_version: 1,
                    id: id.clone(),
                    title: (*title).to_string(),
                    author_note: note.map(ToString::to_string),
                    servings_base: 4,
                    prep_minutes: *prep,
                    cook_minutes: *cook,
                    difficulty: *difficulty,
                    category: *category,
                    flavors: FlavorProfile {
                        sweet: if *category == DishCategory::Dessert { 4 } else { 1 },
                        salty: 3,
                        sour: 1,
                        bitter: 0,
                        umami: 3,
                        spicy: 0,
                    },
                    ingredients,
                    steps: vec![
                        StepItem {
                            step_number: 1,
                            instruction: "Preparar y pesar todos los ingredientes frescos en la encimera."
                                .to_string(),
                            timer_seconds: Some(300),
                            temperature_celsius: None,
                        },
                        StepItem {
                            step_number: 2,
                            instruction: format!(
                                "Cocinar siguiendo la tradición familiar de «{title}» hasta su punto exacto."
                            ),
                            timer_seconds: Some(u32::from((*cook).max(5)) * 60),
                            temperature_celsius: if *category == DishCategory::Dessert {
                                Some(180)
                            } else {
                                None
                            },
                        },
                    ],
                };

                // Receta #1 con foto de alta resolución (>= 300 DPI: 2200x900 px para caja ~133x48 mm)
                // Receta #5 con foto familiar antigua de móvil viejo (< 220 DPI: 420x280 px -> ~80 DPI)
                let cover_photo = if idx == 0 {
                    Some(BookPhotoAsset {
                        media_id: "foto_alta_res".to_string(),
                        recipe_id: id,
                        width_px: 2200,
                        height_px: 900,
                        image_bytes: Some(TINY_VALID_PNG.to_vec()),
                        format_ext: "png".to_string(),
                    })
                } else if idx == 4 {
                    Some(BookPhotoAsset {
                        media_id: "foto_antigua_baja_res".to_string(),
                        recipe_id: id,
                        width_px: 420,
                        height_px: 280,
                        image_bytes: Some(TINY_VALID_PNG.to_vec()),
                        format_ext: "png".to_string(),
                    })
                } else {
                    None
                };

                CuratableRecipe {
                    doc,
                    family_rating: Some(if idx % 2 == 0 { 5 } else { 4 }),
                    times_cooked: u32::try_from((15 - idx) * 2).unwrap_or(1),
                    family_author: Some("Abuela Carmen".to_string()),
                    cover_photo,
                }
            },
        )
        .collect()
}

struct MockWarmChapterAssistant;

impl OnDeviceAssistant for MockWarmChapterAssistant {
    fn capability(&self) -> LocalAiCapability {
        LocalAiCapability::AppleFoundationModels
    }

    fn structure_ocr_recipe(&self, _clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError> {
        Err(LocalAiError::NotSupported)
    }

    fn polish_improvement_tips(
        &self,
        _recipe: &RecipeDocV1,
        _rule_hints: &[String],
    ) -> Result<Vec<String>, LocalAiError> {
        Err(LocalAiError::NotSupported)
    }

    fn organize_book_chapters(
        &self,
        compact_catalog: &str,
        user_theme: &str,
    ) -> Result<BookOutline, LocalAiError> {
        assert!(
            compact_catalog.len() <= 3_200,
            "cada lote enviado al LLM móvil debe respetar el techo estricto de ventana de contexto"
        );
        let ids: Vec<String> = compact_catalog
            .lines()
            .filter_map(|l| l.split('|').next().map(ToString::to_string))
            .collect();
        let mid = ids.len() / 2;
        Ok(BookOutline {
            book_title_suggestion: Some(format!("{user_theme} — Edición Curada")),
            chapters: vec![
                BookChapterPlan {
                    title: "Sabores de Diario y Cuchara".to_string(),
                    subtitle: Some("Platos que reconfortan toda la semana".to_string()),
                    recipe_ids: ids[..mid].to_vec(),
                },
                BookChapterPlan {
                    title: "Fiestas, Domingos y Sobremesas Dulces".to_string(),
                    subtitle: Some("Para celebrar alrededor de la mesa".to_string()),
                    recipe_ids: ids[mid..].to_vec(),
                },
            ],
        })
    }
}

#[test]
fn compiles_15_recipe_print_ready_interior_and_cover_pdfs_with_exact_bleed_spine_and_dpi_audit() {
    assert_eq!(inspect_image_dimensions(TINY_VALID_PNG), Some((1, 1)));
    assert!(compute_effective_dpi(2200, 900, 133.0, 48.0) >= MIN_PRINT_DPI);
    assert!(compute_effective_dpi(420, 280, 133.0, 48.0) < MIN_PRINT_DPI);

    let recipes = build_fifteen_varied_spanish_recipes();
    assert_eq!(recipes.len(), 15);
    let original_notes: Vec<Option<String>> =
        recipes.iter().map(|r| r.doc.author_note.clone()).collect();

    let project = BookProjectSpec {
        title: "El Gran Recetario de Casa".to_string(),
        subtitle: Some("Quince joyas de nuestra cocina mediterránea".to_string()),
        dedication: Some(
            "Para nuestros hijos y nietos, que siempre encuentren aquí el olor del hogar."
                .to_string(),
        ),
        trim_size: TrimSize::Editorial170x240,
        binding_type: BindingType::Hardcover,
        paper_ppi: 400,
        template_style: BookTemplateStyle::ClassicFamily,
        custom_outline: None,
    };

    let bundle = compile_book_pdfs(&project, &recipes, None).expect("compile 15-recipe book");

    // 1. Validar que las notas familiares (author_note) jamás se alteran
    let after_notes: Vec<Option<String>> =
        recipes.iter().map(|r| r.doc.author_note.clone()).collect();
    assert_eq!(original_notes, after_notes);

    // 2. Validar auditoría DPI: 2 fotos auditadas, 1 aviso (< 220 DPI) adaptado a SafeCompactFrame
    assert_eq!(bundle.dpi_report.audited_photos, 2);
    assert!(!bundle.dpi_report.all_pass_threshold);
    assert_eq!(bundle.dpi_report.warnings.len(), 1);
    assert_eq!(
        bundle.dpi_report.warnings[0].applied_layout,
        PhotoLayoutMode::SafeCompactFrame
    );
    assert!(bundle.dpi_report.warnings[0].effective_dpi < MIN_PRINT_DPI);

    // 3. Validar que ambos PDFs son documentos PDF válidos y multi-página
    assert!(bundle.interior_pdf.starts_with(b"%PDF-1."));
    assert!(bundle.cover_pdf.starts_with(b"%PDF-1."));
    assert!(bundle.interior_page_count >= 6);

    // 4. Validar dimensiones físicas reales en el /MediaBox de interior.pdf (170+6 = 176 mm x 240+6 = 246 mm)
    assert_eq!(bundle.interior_dimensions.bleed_mm, BLEED_MM);
    assert_eq!(bundle.interior_dimensions.gutter_mm, 22.0);
    let (int_w_mm, int_h_mm) =
        extract_first_pdf_mediabox_mm(&bundle.interior_pdf).expect("interior MediaBox");
    assert!(
        (int_w_mm - 176.0).abs() < 0.2 && (int_h_mm - 246.0).abs() < 0.2,
        "interior.pdf debe medir exactamente 176x246 mm con sangrado de 3 mm (obtenido: {int_w_mm:.2}x{int_h_mm:.2} mm)"
    );

    // 5. Validar cálculo exacto del lomo y dimensiones físicas en el /MediaBox de cover.pdf
    let expected_text_block =
        ((f64::from(bundle.interior_page_count) / 400.0) * MM_PER_INCH * 100.0).round() / 100.0;
    let expected_spine = ((expected_text_block + 2.4) * 100.0).round() / 100.0;
    let expected_spread_w = ((2.0 * 170.0 + expected_spine + 6.0) * 100.0).round() / 100.0;
    assert!((bundle.cover_dimensions.spine_width_mm - expected_spine).abs() < 0.02);

    let (cov_w_mm, cov_h_mm) =
        extract_first_pdf_mediabox_mm(&bundle.cover_pdf).expect("cover MediaBox");
    assert!(
        (cov_w_mm - expected_spread_w).abs() < 0.2 && (cov_h_mm - 246.0).abs() < 0.2,
        "cover.pdf debe medir {expected_spread_w:.2}x246.00 mm (obtenido: {cov_w_mm:.2}x{cov_h_mm:.2} mm)"
    );

    // 6. Validar variante Espiral (gutter ampliado a 28 mm) + curaduría asistida por OnDeviceAssistant en lotes compactos
    let coil_project = BookProjectSpec {
        binding_type: BindingType::Coil,
        template_style: BookTemplateStyle::KitchenCoil,
        ..project
    };
    let ai_assistant = MockWarmChapterAssistant;
    let coil_bundle = compile_book_pdfs(&coil_project, &recipes, Some(&ai_assistant))
        .expect("compile coil + assistant book");
    assert!(coil_bundle.used_on_device_assistant);
    assert_eq!(coil_bundle.interior_dimensions.gutter_mm, 28.0);
    assert_eq!(coil_bundle.cover_dimensions.board_allowance_mm, 0.0);
    assert!(coil_bundle.interior_pdf.starts_with(b"%PDF-1."));
    assert!(coil_bundle.cover_pdf.starts_with(b"%PDF-1."));
}

#[test]
fn compiles_only_the_chosen_recipes_in_the_chosen_parts() {
    let recipes = build_fifteen_varied_spanish_recipes();
    let id = |i: usize| recipes[i].doc.id.clone();
    let part = |title: &str, recipe_ids: Vec<String>| BookChapterPlan {
        title: title.to_string(),
        subtitle: None,
        recipe_ids,
    };
    let project = |chapters: Vec<BookChapterPlan>| BookProjectSpec {
        title: "De la abuela".to_string(),
        subtitle: None,
        dedication: None,
        trim_size: TrimSize::Editorial170x240,
        binding_type: BindingType::Hardcover,
        paper_ppi: 400,
        template_style: BookTemplateStyle::ClassicFamily,
        custom_outline: Some(BookOutline {
            book_title_suggestion: None,
            chapters,
        }),
    };
    let all: Vec<String> = (0..recipes.len()).map(id).collect();

    let full = compile_book_pdfs(&project(vec![part("Todas", all)]), &recipes, None)
        .expect("compile the whole book");
    let chosen = vec![
        part("De domingo", vec![id(4), id(0)]),
        part("Para Navidad", vec![id(2)]),
    ];
    let bundle = compile_book_pdfs(&project(chosen.clone()), &recipes, None)
        .expect("compile a book with three of the fifteen recipes");
    assert_eq!(bundle.outline.chapters, chosen);
    assert!(bundle.interior_page_count < full.interior_page_count);

    for wrong in [
        vec![part("Repetida", vec![id(0), id(0)])],
        vec![part("Borrada", vec!["no-existe".to_string()])],
        vec![part("Vacía", vec![])],
        vec![part(" ", vec![id(0)])],
    ] {
        assert!(compile_book_pdfs(&project(wrong), &recipes, None).is_err());
    }
}
