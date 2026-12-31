// Contratos tipados 1:1 con los crates de Rust (`domain`, `nutrition`, `db`, `book-engine`, `crypto`).
// CERO lógica de negocio en TypeScript (AGENTS.md Guardarraíl #3).

export type Difficulty = 'easy' | 'medium' | 'hard';
export type DishCategory = 'starter' | 'main' | 'soup' | 'dessert' | 'sauce' | 'drink';
export type ScalingMode = 'linear' | 'sublinear_spice' | 'leavening' | 'fixed_frying';
export type SubstitutionGoal =
  | 'lower_fat'
  | 'gluten_free'
  | 'vegan'
  | 'boost_umami'
  | 'reduce_sugar';
export type BindingType = 'hardcover' | 'paperback' | 'coil';
export type TrimSize = 'editorial_170x240' | 'compact_a5' | 'square_210x210';
export type BookTemplateStyle = 'classic_family' | 'modern_bento' | 'kitchen_coil';
export type AppTab = 'home' | 'recipes' | 'books' | 'settings';

export interface FlavorProfile {
  sweet: number;
  salty: number;
  sour: number;
  bitter: number;
  umami: number;
  spicy: number;
}

export interface IngredientItem {
  id: string;
  display_text: string;
  canonical_food_id: string | null;
  quantity_value: number | null;
  quantity_unit: string | null;
  normalized_grams: number | null;
  scaling_mode: ScalingMode;
  optional: boolean;
}

export interface StepItem {
  step_number: number;
  instruction: string;
  timer_seconds: number | null;
  temperature_celsius: number | null;
}

export interface RecipeDocV1 {
  schema_version: number;
  id: string;
  title: string;
  author_note: string | null;
  servings_base: number;
  prep_minutes: number;
  cook_minutes: number;
  difficulty: Difficulty;
  category: DishCategory;
  flavors: FlavorProfile;
  ingredients: IngredientItem[];
  steps: StepItem[];
}

export interface RecipeCardItem {
  doc: RecipeDocV1;
  slug: string;
  total_minutes: number;
  dietary_flags: string[];
  times_cooked: number;
  family_rating: number | null;
  cover_data_url: string | null;
}

export interface ScaledIngredient {
  item: IngredientItem;
  applied_factor: number;
  culinary_notice: string | null;
}

export interface ScaledRecipe {
  base_servings: number;
  target_servings: number;
  ingredients: ScaledIngredient[];
  notices: string[];
}

export interface NutritionPerServingView {
  kcal: number;
  protein_g: number;
  carbs_g: number;
  sugars_g: number;
  fat_g: number;
  saturated_fat_g: number;
  fiber_g: number;
  sodium_mg: number;
  allergens: string[];
  dietary_badges: string[];
  confidence_coverage: number;
}

export interface VariantSuggestionItem {
  rule_id: string;
  goal: SubstitutionGoal;
  ingredient_text: string;
  replacement_text_es: string;
  technique_note_es: string | null;
  attribution_note_es: string;
}

export interface SearchDetectedFilters {
  max_minutes: number | null;
  category: DishCategory | null;
  min_spicy: number | null;
  dietary_flags: string[];
}

export interface HybridSearchResponse {
  items: RecipeCardItem[];
  detected_filters: SearchDetectedFilters;
  elapsed_ms: number;
}

export interface BookChapterView {
  title: string;
  subtitle: string | null;
  recipe_ids: string[];
}

export interface DpiWarningView {
  recipe_id: string;
  recipe_title: string;
  effective_dpi: number;
  minimum_required_dpi: number;
  message_es: string;
}

export interface BookPreviewState {
  title: string;
  subtitle: string;
  dedication: string;
  binding_type: BindingType;
  trim_size: TrimSize;
  paper_ppi: number;
  template_style: BookTemplateStyle;
  estimated_pages: number;
  spine_width_mm: number;
  gutter_mm: number;
  chapters: BookChapterView[];
  audited_photos: number;
  minimum_observed_dpi: number | null;
  all_photos_pass_dpi: boolean;
  dpi_warnings: DpiWarningView[];
}

export interface CompiledBookDownload {
  interior_pdf_b64: string;
  cover_pdf_b64: string;
  interior_page_count: number;
  spine_width_mm: number;
  spread_width_mm: number;
  spread_height_mm: number;
}

export interface PrintQuoteView {
  quote_id: string;
  currency: string;
  printing_cents: number;
  shipping_cents: number;
  total_cents: number;
  estimated_delivery_days: number;
}

export interface BackupStatusView {
  runtime_label: string;
  local_ai_status: string;
  biometric_available: boolean;
  wake_lock_active: boolean;
  last_backup_iso: string | null;
  active_recipes_count: number;
  mailbox_invite_url: string | null;
}

export interface DirectShareCreated {
  share_url: string;
  fragment_key: string;
  byte_length: number;
}

export interface LinkedBrowserView {
  channel_id: string;
  device_label: string;
  relay_base_url: string;
  paired_at_unix: number;
  last_synced_seq: number;
  revoked: boolean;
}

export interface RecetarioBackend {
  readonly runtimeKind: 'tauri' | 'wasm-pwa';
  listRecipes(): Promise<RecipeCardItem[]>;
  searchHybrid(query: string, quickFilter?: string | null): Promise<HybridSearchResponse>;
  captureFromOcrText(rawOcrText: string): Promise<RecipeCardItem>;
  importFromHtmlOrUrl(urlOrHtml: string): Promise<RecipeCardItem>;
  scaleRecipe(recipe: RecipeDocV1, targetServings: number): Promise<ScaledRecipe>;
  analyzeNutrition(recipe: RecipeDocV1): Promise<NutritionPerServingView>;
  suggestVariants(recipe: RecipeDocV1, goal: SubstitutionGoal): Promise<VariantSuggestionItem[]>;
  saveVariantAsNewRecipe(
    baseRecipe: RecipeDocV1,
    goal: SubstitutionGoal,
    suggestions: VariantSuggestionItem[],
  ): Promise<RecipeCardItem>;
  attachPhotoDataUrl(recipeId: string, dataUrl: string): Promise<RecipeCardItem>;
  setCookingWakeLock(enabled: boolean): Promise<boolean>;
  previewBookStudio(
    spec: Pick<
      BookPreviewState,
      'title' | 'subtitle' | 'dedication' | 'binding_type' | 'trim_size' | 'paper_ppi' | 'template_style'
    >,
    chaptersOverride?: BookChapterView[],
  ): Promise<BookPreviewState>;
  compileBookPdfs(
    spec: Pick<
      BookPreviewState,
      'title' | 'subtitle' | 'dedication' | 'binding_type' | 'trim_size' | 'paper_ppi' | 'template_style'
    >,
    chaptersOverride?: BookChapterView[],
  ): Promise<CompiledBookDownload>;
  quotePrintOrder(pageCount: number, bindingType: BindingType, copies: number): Promise<PrintQuoteView>;
  getBackupStatus(): Promise<BackupStatusView>;
  exportEncryptedBackup(passphrase: string | null): Promise<{ filename: string; bytes_b64: string; unique_blobs: number }>;
  createDirectShareLink(recipe: RecipeDocV1): Promise<DirectShareCreated>;
  importDirectSharePayload(opaqueBlob: Uint8Array, fragmentKey: string): Promise<RecipeCardItem>;
  createCollaborativeMailbox(boxId: string): Promise<string>;
  submitToCollaborativeMailbox(
    inviteUrl: string,
    recipe: RecipeDocV1,
  ): Promise<{ box_id: string; sealed_bytes: number }>;
  pairWebQrSession?(
    relayBaseUrl: string,
    qrUri: string,
    deviceLabel: string,
  ): Promise<LinkedBrowserView>;
  listLinkedBrowsers?(): Promise<LinkedBrowserView[]>;
  revokeLinkedBrowser?(channelId: string): Promise<LinkedBrowserView>;
}
