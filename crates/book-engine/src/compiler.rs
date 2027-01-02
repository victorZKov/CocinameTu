use std::collections::HashMap;
use std::io::Cursor;
use std::sync::OnceLock;

use recetario_domain::{normalize_search_text, Difficulty, DishCategory};
use serde::{Deserialize, Serialize};
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::{PdfOptions, PdfStandard, PdfStandards};

use crate::curation::{curate_book_chapters, BookCurationOptions, CuratableRecipe};
use crate::dpi::{
    audit_photo_for_box, BookPhotoAsset, DpiAuditReport, DpiWarning, PhotoLayoutMode,
    MIN_PRINT_DPI, MM_PER_INCH,
};
use crate::{
    BindingType, BookEngineError, BookProjectSpec, BookTemplateStyle, CompiledBookBundle,
    CoverDimensions, InteriorDimensions, BLEED_MM,
};

const TEMPLATE_CLASSIC_FAMILY: &str =
    include_str!("../../../assets/typst_templates/classic_family.typ");
const TEMPLATE_MODERN_BENTO: &str =
    include_str!("../../../assets/typst_templates/modern_bento.typ");
const TEMPLATE_KITCHEN_COIL: &str =
    include_str!("../../../assets/typst_templates/kitchen_coil.typ");
const TEMPLATE_COVER_SPREAD: &str =
    include_str!("../../../assets/typst_templates/cover_spread.typ");

struct SharedTypstContext {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

fn shared_typst_context() -> &'static SharedTypstContext {
    static CTX: OnceLock<SharedTypstContext> = OnceLock::new();
    CTX.get_or_init(|| {
        let mut fonts = Vec::new();
        for raw_font in typst_assets::fonts() {
            let buffer = Bytes::new(raw_font);
            for font in Font::iter(buffer) {
                fonts.push(font);
            }
        }
        let book = FontBook::from_fonts(fonts.iter());
        SharedTypstContext {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(book),
            fonts,
        }
    })
}

struct InMemoryTypstWorld {
    ctx: &'static SharedTypstContext,
    main_id: FileId,
    main_source: Source,
    files: HashMap<FileId, Bytes>,
}

impl InMemoryTypstWorld {
    fn new(
        main_template: &str,
        virtual_files: Vec<(&str, Vec<u8>)>,
    ) -> Result<Self, BookEngineError> {
        let ctx = shared_typst_context();
        let main_id = virtual_file_id("/main.typ")?;
        let main_source = Source::new(main_id, main_template.to_string());
        let mut files = HashMap::with_capacity(virtual_files.len());
        for (vpath, content) in virtual_files {
            let id = virtual_file_id(vpath)?;
            files.insert(id, Bytes::new(content));
        }
        Ok(Self {
            ctx,
            main_id,
            main_source,
            files,
        })
    }
}

fn virtual_file_id(path: &str) -> Result<FileId, BookEngineError> {
    let vpath = VirtualPath::new(path).map_err(|e| {
        BookEngineError::TypstCompilation(format!("ruta interna no válida «{path}»: {e:?}"))
    })?;
    Ok(RootedPath::new(VirtualRoot::Project, vpath).intern())
}

impl World for InMemoryTypstWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.ctx.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.ctx.book
    }

    fn main(&self) -> FileId {
        self.main_id
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main_id {
            Ok(self.main_source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.files
            .get(&id)
            .cloned()
            .ok_or_else(|| FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.ctx.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        Datetime::from_ymd(2026, 12, 31)
    }
}

#[derive(Serialize)]
struct TypstBookDataPayload {
    title: String,
    subtitle: Option<String>,
    dedication: Option<String>,
    trim_label: String,
    binding_label: String,
    page_width_mm: f64,
    page_height_mm: f64,
    bleed_mm: f64,
    gutter_mm: f64,
    outer_margin_mm: f64,
    total_recipes: usize,
    chapters: Vec<TypstChapterPayload>,
    ingredient_index: Vec<TypstIngredientIndexEntry>,
}

#[derive(Serialize)]
struct TypstChapterPayload {
    title: String,
    subtitle: Option<String>,
    recipes: Vec<TypstRecipePayload>,
}

#[derive(Serialize)]
struct TypstRecipePayload {
    number: usize,
    id: String,
    title: String,
    author_note: Option<String>,
    servings_base: u8,
    total_minutes: u32,
    difficulty_es: String,
    category_es: String,
    photo_path: Option<String>,
    photo_layout: String,
    ingredients: Vec<String>,
    steps: Vec<TypstStepPayload>,
}

#[derive(Serialize)]
struct TypstStepPayload {
    number: u16,
    instruction: String,
    badge: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct TypstIngredientRecipeRef {
    number: usize,
    title: String,
}

#[derive(Serialize)]
struct TypstIngredientIndexEntry {
    ingredient: String,
    recipes: Vec<TypstIngredientRecipeRef>,
}

#[derive(Serialize)]
struct TypstCoverDataPayload {
    title: String,
    subtitle: Option<String>,
    dedication: Option<String>,
    binding_label: String,
    trim_width_mm: f64,
    trim_height_mm: f64,
    bleed_mm: f64,
    spine_width_mm: f64,
    spine_label_mm: String,
    spread_width_mm: f64,
    spread_height_mm: f64,
    interior_pages: u32,
    paper_ppi: u16,
    total_recipes: usize,
    chapter_count: usize,
}

/// Calcula el grosor físico del bloque de hojas en milímetros a partir del número de páginas y `paper_ppi` (Pages Per Inch).
pub fn compute_text_block_thickness_mm(
    page_count: u32,
    paper_ppi: u16,
) -> Result<f64, BookEngineError> {
    if page_count == 0 {
        return Err(BookEngineError::InvalidSpecification(
            "page_count no puede ser 0".to_string(),
        ));
    }
    if !(100..=1_200).contains(&paper_ppi) {
        return Err(BookEngineError::InvalidSpecification(format!(
            "paper_ppi fuera de rango de imprenta (100..=1200): {paper_ppi}"
        )));
    }
    let thickness = (f64::from(page_count) / f64::from(paper_ppi)) * MM_PER_INCH;
    Ok((thickness * 100.0).round() / 100.0)
}

/// Calcula las dimensiones físicas exactas del lienzo desplegado `cover.pdf` (Contraportada + Lomo + Portada + Sangrado).
pub fn compute_cover_dimensions(
    trim_width_mm: f64,
    trim_height_mm: f64,
    interior_page_count: u32,
    paper_ppi: u16,
    binding: BindingType,
) -> Result<CoverDimensions, BookEngineError> {
    let text_block_mm = compute_text_block_thickness_mm(interior_page_count, paper_ppi)?;
    let board_allowance_mm = match binding {
        BindingType::Hardcover => 2.4,
        BindingType::Paperback | BindingType::Coil => 0.0,
    };
    let spine_width_mm = ((text_block_mm + board_allowance_mm) * 100.0).round() / 100.0;
    let spread_width_mm =
        (((2.0 * trim_width_mm) + spine_width_mm + (2.0 * BLEED_MM)) * 100.0).round() / 100.0;
    let spread_height_mm = ((trim_height_mm + (2.0 * BLEED_MM)) * 100.0).round() / 100.0;

    Ok(CoverDimensions {
        trim_width_mm,
        trim_height_mm,
        bleed_mm: BLEED_MM,
        text_block_mm,
        board_allowance_mm,
        spine_width_mm,
        spread_width_mm,
        spread_height_mm,
    })
}

/// Compila en memoria `interior.pdf` y `cover.pdf` a partir de la especificación editorial y las recetas seleccionadas.
pub fn compile_book_pdfs(
    project: &BookProjectSpec,
    recipes: &[CuratableRecipe],
    assistant: Option<&dyn recetario_domain::OnDeviceAssistant>,
) -> Result<CompiledBookBundle, BookEngineError> {
    compile_book_pdfs_with_food_names(project, recipes, assistant, None)
}

/// Compila en memoria `interior.pdf` y `cover.pdf` aceptando un mapa opcional de `canonical_food_id -> nombre legible`
/// para mostrar las entradas del índice de ingredientes con ortografía y tildes correctas.
pub fn compile_book_pdfs_with_food_names(
    project: &BookProjectSpec,
    recipes: &[CuratableRecipe],
    assistant: Option<&dyn recetario_domain::OnDeviceAssistant>,
    food_names: Option<&HashMap<String, String>>,
) -> Result<CompiledBookBundle, BookEngineError> {
    project.validate()?;
    for r in recipes {
        r.doc.validate()?;
    }

    let curation_opts = BookCurationOptions {
        theme_title: Some(project.title.clone()),
        ..BookCurationOptions::default()
    };

    let curated_plan = if let Some(ref custom_outline) = project.custom_outline {
        let expected_ids: Vec<String> = recipes.iter().map(|r| r.doc.id.clone()).collect();
        custom_outline
            .validate_against_ids(&expected_ids)
            .map_err(|e| BookEngineError::InvalidSpecification(e.to_string()))?;
        crate::curation::CuratedBookPlan {
            outline: custom_outline.clone(),
            used_on_device_assistant: false,
            batches_processed: 1,
        }
    } else {
        curate_book_chapters(recipes, &curation_opts, assistant)?
    };

    let recipe_map: HashMap<&str, &CuratableRecipe> =
        recipes.iter().map(|r| (r.doc.id.as_str(), r)).collect();

    let (trim_w, trim_h) = project.trim_size.dimensions_mm();
    let gutter_mm = project.binding_type.gutter_mm();
    let outer_margin_mm = 15.0;
    let hero_box_width_mm = (trim_w - gutter_mm - outer_margin_mm).max(60.0);
    let hero_box_height_mm = 48.0;

    let mut photo_collector = PhotoMountCollector {
        hero_box_width_mm,
        hero_box_height_mm,
        audited_photos: 0,
        min_dpi: None,
        warnings: Vec::new(),
        virtual_files: Vec::new(),
    };

    // Índice alfabético por ingrediente agrupado por `canonical_food_id` (o texto normalizado si falta)
    let mut ingredient_acc = IngredientIndexAccumulator::new();

    let mut typst_chapters = Vec::with_capacity(curated_plan.outline.chapters.len());
    let mut running_number = 0usize;

    for ch in &curated_plan.outline.chapters {
        let mut ch_recipes = Vec::with_capacity(ch.recipe_ids.len());
        for rec_id in &ch.recipe_ids {
            let Some(entry) = recipe_map.get(rec_id.as_str()) else {
                continue;
            };
            running_number += 1;
            let doc = &entry.doc;

            let (photo_layout, photo_vpath) = if let Some(ref photo) = entry.cover_photo {
                photo_collector.prepare(&doc.title, photo)
            } else {
                (PhotoLayoutMode::NoPhoto, None)
            };

            // Registrar cada ingrediente en el índice alfabético final
            ingredient_acc.record_recipe_ingredients(
                running_number,
                &doc.title,
                &doc.ingredients,
                food_names,
            );

            let typst_steps = doc
                .steps
                .iter()
                .map(|s| {
                    let badge = match (s.timer_seconds, s.temperature_celsius) {
                        (Some(sec), Some(temp)) => {
                            Some(format!("{} min · {} °C", sec.div_ceil(60), temp))
                        }
                        (Some(sec), None) => Some(format!("{} min", sec.div_ceil(60))),
                        (None, Some(temp)) => Some(format!("{temp} °C")),
                        (None, None) => None,
                    };
                    TypstStepPayload {
                        number: s.step_number,
                        instruction: s.instruction.clone(),
                        badge,
                    }
                })
                .collect();

            ch_recipes.push(TypstRecipePayload {
                number: running_number,
                id: doc.id.clone(),
                title: doc.title.clone(),
                // La nota familiar se preserva byte a byte intacta
                author_note: doc.author_note.clone(),
                servings_base: doc.servings_base,
                total_minutes: u32::from(doc.total_minutes()),
                difficulty_es: difficulty_label_es(doc.difficulty).to_string(),
                category_es: category_label_es(doc.category).to_string(),
                photo_path: photo_vpath,
                photo_layout: photo_layout.as_str().to_string(),
                ingredients: doc
                    .ingredients
                    .iter()
                    .map(|i| i.display_text.clone())
                    .collect(),
                steps: typst_steps,
            });
        }

        if !ch_recipes.is_empty() {
            typst_chapters.push(TypstChapterPayload {
                title: ch.title.clone(),
                subtitle: ch.subtitle.clone(),
                recipes: ch_recipes,
            });
        }
    }

    let ingredient_index = ingredient_acc.into_sorted_entries();

    let interior_dims = InteriorDimensions {
        trim_width_mm: trim_w,
        trim_height_mm: trim_h,
        bleed_mm: BLEED_MM,
        page_width_mm: trim_w + (2.0 * BLEED_MM),
        page_height_mm: trim_h + (2.0 * BLEED_MM),
        gutter_mm,
        outer_margin_mm,
    };

    let book_data = TypstBookDataPayload {
        title: project.title.clone(),
        subtitle: project.subtitle.clone(),
        dedication: project.dedication.clone(),
        trim_label: project.trim_size.label().to_string(),
        binding_label: project.binding_type.label_es().to_string(),
        page_width_mm: interior_dims.page_width_mm,
        page_height_mm: interior_dims.page_height_mm,
        bleed_mm: interior_dims.bleed_mm,
        gutter_mm: interior_dims.gutter_mm,
        outer_margin_mm: interior_dims.outer_margin_mm,
        total_recipes: running_number,
        chapters: typst_chapters,
        ingredient_index,
    };

    let book_data_bytes = serde_json::to_vec(&book_data)
        .map_err(|e| BookEngineError::Serialization(e.to_string()))?;
    let mut interior_files: Vec<(&str, Vec<u8>)> =
        Vec::with_capacity(photo_collector.virtual_files.len() + 1);
    interior_files.push(("/book_data.json", book_data_bytes));
    for (ref path, ref bytes) in &photo_collector.virtual_files {
        interior_files.push((path.as_str(), bytes.clone()));
    }

    let selected_template = match project.template_style {
        BookTemplateStyle::ClassicFamily => TEMPLATE_CLASSIC_FAMILY,
        BookTemplateStyle::ModernBento => TEMPLATE_MODERN_BENTO,
        BookTemplateStyle::KitchenCoil => TEMPLATE_KITCHEN_COIL,
    };

    // 1. Compilar interior.pdf
    let interior_world = InMemoryTypstWorld::new(selected_template, interior_files)?;
    let interior_doc = compile_typst_document(&interior_world)?;
    let interior_page_count = u32::try_from(interior_doc.pages().len()).unwrap_or(1);
    let interior_pdf = export_accessible_pdf(&interior_doc)?;

    // 2. Calcular lomo exacto según page_count real de interior.pdf y paper_ppi, y compilar cover.pdf
    let cover_dims = compute_cover_dimensions(
        trim_w,
        trim_h,
        interior_page_count,
        project.paper_ppi,
        project.binding_type,
    )?;

    let cover_payload = TypstCoverDataPayload {
        title: project.title.clone(),
        subtitle: project.subtitle.clone(),
        dedication: project.dedication.clone(),
        binding_label: project.binding_type.label_es().to_string(),
        trim_width_mm: cover_dims.trim_width_mm,
        trim_height_mm: cover_dims.trim_height_mm,
        bleed_mm: cover_dims.bleed_mm,
        spine_width_mm: cover_dims.spine_width_mm,
        spine_label_mm: format!("{:.2}", cover_dims.spine_width_mm),
        spread_width_mm: cover_dims.spread_width_mm,
        spread_height_mm: cover_dims.spread_height_mm,
        interior_pages: interior_page_count,
        paper_ppi: project.paper_ppi,
        total_recipes: running_number,
        chapter_count: curated_plan.outline.chapters.len(),
    };
    let cover_bytes = serde_json::to_vec(&cover_payload)
        .map_err(|e| BookEngineError::Serialization(e.to_string()))?;

    let cover_world = InMemoryTypstWorld::new(
        TEMPLATE_COVER_SPREAD,
        vec![("/cover_data.json", cover_bytes)],
    )?;
    let cover_doc = compile_typst_document(&cover_world)?;
    let cover_pdf = export_accessible_pdf(&cover_doc)?;

    let dpi_report = DpiAuditReport {
        audited_photos: photo_collector.audited_photos,
        minimum_observed_dpi: photo_collector.min_dpi,
        all_pass_threshold: photo_collector.warnings.is_empty(),
        warnings: photo_collector.warnings,
    };

    Ok(CompiledBookBundle {
        interior_pdf,
        cover_pdf,
        interior_page_count,
        interior_dimensions: interior_dims,
        cover_dimensions: cover_dims,
        outline: curated_plan.outline,
        dpi_report,
        used_on_device_assistant: curated_plan.used_on_device_assistant,
    })
}

enum DetectedImageFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Unknown,
}

fn detect_image_format(bytes: &[u8]) -> DetectedImageFormat {
    if bytes.len() >= 8 && bytes.get(..8) == Some(b"\x89PNG\r\n\x1a\n") {
        DetectedImageFormat::Png
    } else if bytes.len() >= 3 && bytes.get(..3) == Some(&[0xFF, 0xD8, 0xFF]) {
        DetectedImageFormat::Jpeg
    } else if bytes.len() >= 6
        && (bytes.get(..6) == Some(b"GIF87a") || bytes.get(..6) == Some(b"GIF89a"))
    {
        DetectedImageFormat::Gif
    } else if bytes.len() >= 12
        && bytes.get(..4) == Some(b"RIFF")
        && bytes.get(8..12) == Some(b"WEBP")
    {
        DetectedImageFormat::WebP
    } else {
        DetectedImageFormat::Unknown
    }
}

fn convert_webp_to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
        .map_err(|e| format!("no se pudo decodificar WebP: {e}"))?;
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .map_err(|e| format!("no se pudo codificar PNG: {e}"))?;
    Ok(png_bytes)
}

struct PhotoMountCollector {
    hero_box_width_mm: f64,
    hero_box_height_mm: f64,
    audited_photos: usize,
    min_dpi: Option<f64>,
    warnings: Vec<DpiWarning>,
    virtual_files: Vec<(String, Vec<u8>)>,
}

impl PhotoMountCollector {
    fn prepare(
        &mut self,
        recipe_title: &str,
        photo: &BookPhotoAsset,
    ) -> (PhotoLayoutMode, Option<String>) {
        self.audited_photos += 1;

        let Some(ref raw_img) = photo.image_bytes else {
            let (layout, dpi, maybe_warn) = audit_photo_for_box(
                recipe_title,
                photo,
                self.hero_box_width_mm,
                self.hero_box_height_mm,
            );
            self.min_dpi = Some(self.min_dpi.map_or(dpi, |cur| cur.min(dpi)));
            if let Some(w) = maybe_warn {
                self.warnings.push(w);
            }
            return (layout, None);
        };

        let prepared = match detect_image_format(raw_img) {
            DetectedImageFormat::Png => Ok(("png", raw_img.clone())),
            DetectedImageFormat::Jpeg => Ok(("jpg", raw_img.clone())),
            DetectedImageFormat::Gif => Ok(("gif", raw_img.clone())),
            DetectedImageFormat::WebP => convert_webp_to_png(raw_img).map(|png| ("png", png)),
            DetectedImageFormat::Unknown => Err("formato de imagen no compatible".to_string()),
        };

        match prepared {
            Ok((clean_ext, mounted_bytes)) => {
                let (layout, dpi, maybe_warn) = audit_photo_for_box(
                    recipe_title,
                    photo,
                    self.hero_box_width_mm,
                    self.hero_box_height_mm,
                );
                self.min_dpi = Some(self.min_dpi.map_or(dpi, |cur| cur.min(dpi)));
                if let Some(w) = maybe_warn {
                    self.warnings.push(w);
                }
                let vpath = format!("/media/{}.{clean_ext}", photo.media_id);
                self.virtual_files.push((vpath.clone(), mounted_bytes));
                (layout, Some(vpath))
            }
            Err(reason) => {
                self.warnings.push(DpiWarning {
                    recipe_id: photo.recipe_id.clone(),
                    recipe_title: recipe_title.to_string(),
                    media_id: photo.media_id.clone(),
                    width_px: photo.width_px,
                    height_px: photo.height_px,
                    target_box_width_mm: self.hero_box_width_mm,
                    target_box_height_mm: self.hero_box_height_mm,
                    effective_dpi: 0.0,
                    minimum_required_dpi: MIN_PRINT_DPI,
                    applied_layout: PhotoLayoutMode::NoPhoto,
                    message_es: format!(
                        "La foto de «{recipe_title}» no se pudo incluir ({reason}); se usa la maqueta sin foto."
                    ),
                });
                (PhotoLayoutMode::NoPhoto, None)
            }
        }
    }
}

fn compile_typst_document(world: &InMemoryTypstWorld) -> Result<PagedDocument, BookEngineError> {
    let warned = typst::compile::<PagedDocument>(world);
    warned
        .output
        .map_err(|diags| BookEngineError::TypstCompilation(format_typst_diagnostics(&diags)))
}

/// PDF/UA-1 rechaza el documento entero por datos que escribe la persona (un emoji sin
/// glifo en las fuentes, por ejemplo). En ese caso se exporta el PDF etiquetado normal,
/// para que nunca se quede sin libro.
fn export_accessible_pdf(document: &PagedDocument) -> Result<Vec<u8>, BookEngineError> {
    if let Ok(standards) = PdfStandards::new(&[PdfStandard::Ua_1]) {
        let options = PdfOptions {
            standards,
            ..PdfOptions::default()
        };
        if let Ok(bytes) = typst_pdf::pdf(document, &options) {
            return Ok(bytes);
        }
    }
    let options = PdfOptions {
        tagged: true,
        ..PdfOptions::default()
    };
    typst_pdf::pdf(document, &options)
        .map_err(|diags| BookEngineError::TypstCompilation(format_typst_diagnostics(&diags)))
}

fn format_typst_diagnostics(diags: &[typst::diag::SourceDiagnostic]) -> String {
    diags
        .iter()
        .map(|d| d.message.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

fn difficulty_label_es(d: Difficulty) -> &'static str {
    match d {
        Difficulty::Easy => "Fácil",
        Difficulty::Medium => "Media",
        Difficulty::Hard => "Elaborada",
    }
}

fn category_label_es(c: DishCategory) -> &'static str {
    match c {
        DishCategory::Starter => "Entrante",
        DishCategory::Main => "Principal",
        DishCategory::Soup => "Cuchara",
        DishCategory::Dessert => "Postre",
        DishCategory::Sauce => "Salsa",
        DishCategory::Drink => "Bebida",
    }
}

struct IngredientIndexAccumulator {
    by_key: HashMap<String, (String, Vec<TypstIngredientRecipeRef>)>,
}

impl IngredientIndexAccumulator {
    fn new() -> Self {
        Self {
            by_key: HashMap::new(),
        }
    }

    fn record_recipe_ingredients(
        &mut self,
        running_number: usize,
        recipe_title: &str,
        ingredients: &[recetario_domain::IngredientItem],
        food_names: Option<&HashMap<String, String>>,
    ) {
        for ing in ingredients {
            let label = humanize_ingredient_label(
                ing.canonical_food_id.as_deref(),
                &ing.display_text,
                food_names,
            );
            let norm_label = normalize_search_text(&label);
            if norm_label.is_empty() {
                continue;
            }

            let group_key = ing
                .canonical_food_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| format!("id:{}", id.to_ascii_lowercase()))
                .unwrap_or_else(|| format!("txt:{norm_label}"));

            let slot = self
                .by_key
                .entry(group_key)
                .or_insert_with(|| (label, Vec::new()));
            if !slot.1.iter().any(|r| r.number == running_number) {
                slot.1.push(TypstIngredientRecipeRef {
                    number: running_number,
                    title: recipe_title.to_string(),
                });
            }
        }
    }

    fn into_sorted_entries(self) -> Vec<TypstIngredientIndexEntry> {
        let mut entries: Vec<TypstIngredientIndexEntry> = self
            .by_key
            .into_values()
            .map(|(ingredient, recipes)| TypstIngredientIndexEntry {
                ingredient,
                recipes,
            })
            .collect();
        entries.sort_by(|a, b| {
            normalize_search_text(&a.ingredient)
                .cmp(&normalize_search_text(&b.ingredient))
                .then_with(|| a.ingredient.cmp(&b.ingredient))
        });
        entries
    }
}

fn humanize_ingredient_label(
    canonical_food_id: Option<&str>,
    display_text: &str,
    food_names: Option<&HashMap<String, String>>,
) -> String {
    if let Some(id) = canonical_food_id {
        let id_trimmed = id.trim();
        if !id_trimmed.is_empty() {
            if let Some(name) = food_names.and_then(|map| map.get(id_trimmed)) {
                let name_trimmed = name.trim();
                if !name_trimmed.is_empty() {
                    return capitalize_first(name_trimmed);
                }
            }
        }
    }

    // Extraer el núcleo del ingrediente del texto antes que el identificador ASCII (ej. "250 g de jamón serrano" -> "Jamón serrano")
    let trimmed = display_text.trim();
    if let Some((_, tail)) = trimmed.split_once(" de ") {
        let base = tail.split(',').next().unwrap_or(tail).trim();
        if !base.is_empty() {
            return capitalize_first(base);
        }
    }
    if !trimmed.is_empty() {
        return capitalize_first(trimmed);
    }

    if let Some(id) = canonical_food_id {
        let cleaned = id.trim().replace('_', " ");
        if !cleaned.is_empty() {
            return capitalize_first(&cleaned);
        }
    }

    String::new()
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::{
        new_uuid_v7, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode, StepItem,
        RECIPE_SCHEMA_VERSION_V1,
    };

    fn make_recipe(title: &str, ingredients: Vec<IngredientItem>) -> CuratableRecipe {
        CuratableRecipe {
            doc: RecipeDocV1 {
                schema_version: RECIPE_SCHEMA_VERSION_V1,
                id: new_uuid_v7(),
                title: title.to_string(),
                author_note: None,
                servings_base: 4,
                prep_minutes: 10,
                cook_minutes: 15,
                difficulty: Difficulty::Easy,
                category: DishCategory::Main,
                flavors: FlavorProfile::default(),
                ingredients,
                steps: vec![StepItem {
                    step_number: 1,
                    instruction: "Cocinar y servir.".to_string(),
                    timer_seconds: None,
                    temperature_celsius: None,
                }],
            },
            family_rating: Some(5),
            times_cooked: 3,
            family_author: None,
            cover_photo: None,
        }
    }

    fn make_ing(food_id: Option<&str>, display_text: &str) -> IngredientItem {
        IngredientItem {
            id: new_uuid_v7(),
            canonical_food_id: food_id.map(str::to_string),
            display_text: display_text.to_string(),
            quantity_value: Some(100.0),
            quantity_unit: Some("g".to_string()),
            normalized_grams: Some(100.0),
            scaling_mode: ScalingMode::Linear,
            optional: false,
        }
    }

    #[test]
    fn ingredient_index_labels_keep_spanish_accents() {
        let mut food_names = HashMap::new();
        food_names.insert("limon".to_string(), "Limón".to_string());
        food_names.insert(
            "jamon_serrano".to_string(),
            "Jamón serrano o ibérico".to_string(),
        );

        let recipes = vec![
            make_recipe(
                "Pollo al limón",
                vec![
                    make_ing(Some("limon"), "1 limón"),
                    make_ing(Some("jamon_serrano"), "250 g de jamón serrano"),
                ],
            ),
            make_recipe(
                "Guisantes con jamón",
                vec![make_ing(
                    Some("jamon_serrano"),
                    "100 g de jamón serrano en tacos",
                )],
            ),
        ];

        // 1. Con mapa de catálogo: conserva tildes y nombres canónicos sin ASCII sin tildes
        let mut acc_with_map = IngredientIndexAccumulator::new();
        for (idx, r) in recipes.iter().enumerate() {
            acc_with_map.record_recipe_ingredients(
                idx + 1,
                &r.doc.title,
                &r.doc.ingredients,
                Some(&food_names),
            );
        }
        let index_with_map = acc_with_map.into_sorted_entries();
        let labels_with_map: Vec<&str> = index_with_map
            .iter()
            .map(|e| e.ingredient.as_str())
            .collect();
        assert!(labels_with_map.contains(&"Limón"));
        assert!(labels_with_map.contains(&"Jamón serrano o ibérico"));
        assert!(!labels_with_map.contains(&"Limon"));
        assert!(!labels_with_map.contains(&"Jamon serrano"));

        // Ambas recetas con `jamon_serrano` comparten una sola entrada en el índice
        let jamon_entry = index_with_map
            .iter()
            .find(|e| e.ingredient == "Jamón serrano o ibérico")
            .expect("jamon entry");
        assert_eq!(jamon_entry.recipes.len(), 2);

        // 2. Sin mapa: "250 g de jamón serrano" produce "Jamón serrano" y agrupa por identificador
        assert_eq!(
            humanize_ingredient_label(Some("jamon_serrano"), "250 g de jamón serrano", None),
            "Jamón serrano"
        );
        let mut acc_without_map = IngredientIndexAccumulator::new();
        for (idx, r) in recipes.iter().enumerate() {
            acc_without_map.record_recipe_ingredients(
                idx + 1,
                &r.doc.title,
                &r.doc.ingredients,
                None,
            );
        }
        let index_without_map = acc_without_map.into_sorted_entries();
        assert_eq!(
            index_without_map
                .iter()
                .filter(|e| e.ingredient.to_lowercase().contains("jamón"))
                .count(),
            1,
            "dos ingredientes con el mismo identificador deben compartir entrada aunque tengan textos distintos"
        );
        let jamon_no_map = index_without_map
            .iter()
            .find(|e| e.ingredient == "Jamón serrano")
            .expect("jamon sin mapa");
        assert_eq!(jamon_no_map.recipes.len(), 2);

        // 3. La compilación completa con mapa también produce PDFs válidos
        let bundle = compile_book_pdfs_with_food_names(
            &BookProjectSpec::default(),
            &recipes,
            None,
            Some(&food_names),
        )
        .expect("compile book with food names");
        assert!(bundle.interior_pdf.starts_with(b"%PDF-1."));
        assert!(bundle.cover_pdf.starts_with(b"%PDF-1."));
    }
}
