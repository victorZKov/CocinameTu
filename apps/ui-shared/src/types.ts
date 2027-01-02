// Contratos tipados 1:1 con los crates de Rust (`domain`, `nutrition`, `db`, `book-engine`, `crypto`).
// CERO lógica de negocio en TypeScript (AGENTS.md Guardarraíl #3).

export type Difficulty = 'easy' | 'medium' | 'hard';
export type DishCategory = 'starter' | 'main' | 'soup' | 'dessert' | 'sauce' | 'drink';
export type ScalingMode = 'linear' | 'sublinear_spice' | 'leavening' | 'fixed_frying';
export type SourceType = 'ocr_photo' | 'url' | 'manual' | 'shared';
export type ExtractionEngine = 'apple_fm' | 'gemini_nano' | 'schema_org' | 'rust_heuristic';
export type SubstitutionGoal =
  | 'lower_fat'
  | 'gluten_free'
  | 'vegan'
  | 'boost_umami'
  | 'reduce_sugar';
export type BindingType = 'hardcover' | 'paperback' | 'coil';
export type TrimSize = 'editorial_170x240' | 'compact_a5' | 'square_210x210';
export type BookTemplateStyle = 'classic_family' | 'modern_bento' | 'kitchen_coil';
export type AppTab = 'home' | 'recipes' | 'book' | 'settings';
/** Formas de añadir una receta. */
export type AddWay = 'speak' | 'photo' | 'write' | 'web' | 'paste';

/** Receta tal como la escribe o corrige una persona: ingredientes y pasos, uno por línea. */
export interface WrittenRecipe {
  title: string;
  servings: number;
  ingredients: string;
  steps: string;
  note: string;
}

/** Casilla de la receta que se dicta. `free` es la receta entera contada seguida. */
export type DictationSection = 'title' | 'ingredients' | 'steps' | 'free' | 'note';

export type DictationAvailability =
  | 'available'
  | 'model_download_required'
  | 'permission_required'
  | 'permission_denied'
  | 'unsupported';

export interface DictationListener {
  /** Lo que se está diciendo; sustituye al anterior. */
  onPartial(text: string): void;
  /** Trozo que ya no cambia. */
  onFinal(text: string, confidence: number | null): void;
  /** Volumen de la voz, de 0 a 1. */
  onLevel(level: number): void;
  /** `silence` solo llega cuando la pausa es porque nadie hablaba. */
  onState(state: 'listening' | 'paused' | 'stopped', reason?: 'silence'): void;
  /** Frase lista para enseñar. */
  onError(message: string): void;
}

export interface DictationSession {
  /** Sigue escuchando tras una pausa. */
  resume(): Promise<void>;
  stop(): Promise<void>;
  cancel(): Promise<void>;
}

export interface DictationMark {
  field: 'title' | 'servings' | 'ingredient' | 'steps';
  question: string;
}

export interface DictationDraft {
  fields: WrittenRecipe;
  servings: number | null;
  said: string;
}

/** Dictado en el propio móvil. La voz no se guarda ni se envía. */
export interface Dictation {
  status(): Promise<DictationAvailability>;
  /** Descarga el idioma si falta. */
  prepare(): Promise<DictationAvailability>;
  listen(listener: DictationListener): Promise<DictationSession>;
  /** Ordena lo dicho para una casilla. */
  tidy(section: DictationSection, text: string): Promise<{ text: string; servings: number | null }>;
  /** Reparte en casillas una receta contada seguida. */
  arrange(text: string): Promise<{ fields: WrittenRecipe; servings: number | null }>;
  /** Lo que falta por decir. */
  marks(fields: WrittenRecipe, servingsSaid: boolean): Promise<DictationMark[]>;
  draft(): Promise<DictationDraft | null>;
  keep(section: DictationSection, text: string, confidence: number | null): Promise<void>;
  /** Olvida una parte de lo dicho, o todo con `null`. */
  clear(section: DictationSection | null): Promise<void>;
  save(fields: WrittenRecipe): Promise<RecipeCardItem>;
}

/** Cambio propuesto en una línea. Lo calcula Rust y solo se aplica si la persona lo acepta. */
export interface RecipeSuggestion {
  place: 'ingredients' | 'steps';
  /** Vacío si se añade una línea. */
  before: string;
  after: string;
  why: string | null;
}

export interface RecipeReview {
  /** La misma receta con el texto ordenado. */
  tidy: WrittenRecipe;
  untidy: boolean;
  suggestions: RecipeSuggestion[];
  /** Lo que no cuadra y tiene que mirar la persona. */
  advice: string[];
  /** Casillas obligatorias en blanco. */
  blank: ('title' | 'ingredients' | 'steps')[];
}

/** Con qué se identifica la persona en su móvil. */
export type UnlockWay = 'face' | 'finger' | 'finger_or_face' | 'code';

export interface SetupState {
  /** Ha terminado el asistente de inicio. */
  done: boolean;
  /** Pide identificarse al abrir. */
  lock: boolean;
  /** Ahora mismo está cerrada. */
  locked: boolean;
  /** `null` donde no hay con qué identificarse. */
  way: UnlockWay | null;
}

/** Pantalla que se está viendo. Va en el historial, para que el botón «atrás» del móvil funcione. */
export type AppView =
  | { name: 'welcome'; step: number }
  | { name: 'home' }
  /** `filter`: `mine` o el `space_id` de un buzón. Sin él, todas. */
  | { name: 'recipes'; filter?: string }
  | { name: 'book'; panel?: 'recipes' | 'text' | 'cover' | 'chapters' | 'part' | 'done' }
  | { name: 'settings'; panel?: 'copy' | 'restore' | 'computer' | 'mailbox' | 'privacy' }
  | { name: 'add'; way?: AddWay; step?: number }
  | { name: 'recipe'; id: string }
  | { name: 'edit'; id: string }
  | { name: 'cook'; id: string }
  /** Poner en un buzón la receta `id`. */
  | { name: 'put'; id: string }
  | { name: 'spaces'; panel?: 'create' | 'paste' }
  | { name: 'space'; space: string; panel?: 'people' | 'person' | 'invite' | 'rename' | 'add'; member?: string }
  | { name: 'join'; link: string }
  | { name: 'notices' };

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
  /** Nombre de quien compartió la receta, si llegó de otra persona. */
  shared_by?: string | null;
  /** `id` de la receta de la que esta es variante familiar, si lo es. */
  variant_of_recipe_id?: string | null;
  /** Buzones en los que está. Ausente en la web. */
  spaces?: RecipeSpaceMark[];
  /** La puso otra persona en un buzón: no se puede corregir ni borrar. */
  read_only?: boolean;
}

// --- Buzones compartidos (Fase 9, `BUZONES_SPEC.md` §3.1) ---

export type SpaceStatus = 'waiting' | 'active' | 'rejected' | 'left' | 'removed' | 'closed';

export interface SpaceMemberView {
  member_id: string;
  name: string;
  admin: boolean;
  founder: boolean;
  me: boolean;
}

export interface SpaceRequestView {
  member_id: string;
  name: string;
}

export interface SpaceView {
  space_id: string;
  name: string;
  /** De 0 a 5. */
  color: number;
  status: SpaceStatus;
  my_name: string;
  admin: boolean;
  can_close: boolean;
  last_admin: boolean;
  members: SpaceMemberView[];
  requests: SpaceRequestView[];
  recipe_count: number;
  muted: boolean;
  unsent_changes: number;
}

/** Buzón en el que está una receta. */
export interface RecipeSpaceMark {
  space_id: string;
  name: string;
  color: number;
  author_name: string;
  mine: boolean;
  can_retire: boolean;
}

export type SpaceNoticeKind =
  | 'join_request'
  | 'admitted'
  | 'rejected'
  | 'new_recipes'
  | 'member_joined'
  | 'member_left'
  | 'became_admin'
  | 'removed'
  | 'closed';

export interface SpaceNotice {
  id: string;
  space_id: string;
  space_name: string;
  kind: SpaceNoticeKind;
  person: string | null;
  count: number;
  recipe_id: string | null;
  member_id: string | null;
  /** Segundos desde 1970. */
  at: number;
  seen: boolean;
}

export interface SpaceInvitePreview {
  space_id: string;
  space_name: string;
  invited_by: string;
  /** Situación en ese buzón, si ya se conoce. */
  status: SpaceStatus | null;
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
  /** Pasos con las cantidades ya cambiadas. */
  steps: StepItem[];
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
  protein_ring_fraction: number;
  carbs_ring_fraction: number;
  fat_ring_fraction: number;
  protein_ring_ref_g: number;
  carbs_ring_ref_g: number;
  fat_ring_ref_g: number;
  allergens: string[];
  dietary_badges: string[];
  confidence_coverage: number;
}

export interface ParsedRecipeDraft {
  doc: RecipeDocV1;
  source_type: SourceType;
  extraction_engine: ExtractionEngine;
  nutrition: NutritionPerServingView;
}

export interface VariantSuggestionItem {
  rule_id: string;
  goal: SubstitutionGoal;
  ingredient_id: string;
  ingredient_text: string;
  matched_food_id: string;
  replacement_food_id: string | null;
  replacement_name_es: string | null;
  suggested_grams: number | null;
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
  trim_size?: string;
  paper_ppi?: number;
  shipping_included?: boolean;
  shipping_note?: string | null;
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

// --- Compartir e importar recetas (Fase 7, `SHARING_SPEC.md`) ---

/** Qué se comparte: una o varias recetas, con nombre de envío y remitente opcionales. */
export interface ShareRequest {
  recipe_ids: string[];
  /** Nombre del envío cuando lleva varias recetas ("Navidad en casa"). */
  bundle_title: string | null;
  /** Nombre que verá quien lo reciba ("De: Abuela Carmen"). */
  shared_by: string | null;
  /** Fotos ya reducidas para compartir (data URL), por `id` de receta. Sin entrada, la receta va sin foto. */
  covers: Record<string, string>;
}

export interface ShareLinkRequest extends ShareRequest {
  /** Si es `true`, el servidor recibe en claro un título para la vista previa del chat. */
  public_preview: boolean;
}

/** Enlace activo creado desde este dispositivo. */
export interface ShareLinkView {
  share_id: string;
  /** Enlace completo, con la clave detrás de `#`. */
  share_url: string;
  /** Texto para identificarlo en la lista: título de la receta, nombre del envío o "N recetas". */
  label: string;
  recipe_ids: string[];
  recipe_count: number;
  /** Título que el servidor muestra en la vista previa del chat; `null` si no se envió ninguno. */
  public_hint_title: string | null;
  created_at_unix: number;
  expires_at_unix: number;
  can_revoke: boolean;
}

/** Archivo `.cocina` generado. */
export interface CocinaFileExport {
  filename: string;
  /** Ruta donde la app nativa lo ha guardado; `null` en navegador. */
  saved_path: string | null;
  /** Contenido en base64 para descargarlo desde el navegador; `null` si ya está guardado en disco. */
  bytes_b64: string | null;
  byte_length: number;
  recipe_count: number;
  password_protected: boolean;
}

/** Código QR que contiene la receta completa, sin pasar por ningún servidor. */
export interface OfflineQrView {
  /** `false` si la receta es demasiado larga para un QR; entonces `path_d` va vacío. */
  fits: boolean;
  view_box_size: number;
  path_d: string;
  byte_length: number;
  max_bytes: number;
}

/** Origen de una importación: texto pegado (enlace o contenido de un QR) o un archivo `.cocina`. */
export type ImportSource =
  | { kind: 'text'; text: string }
  | { kind: 'cocina_file'; bytes_b64: string; passphrase: string | null };

export type ImportConflictView =
  | { kind: 'new' }
  | { kind: 'identical'; existing_recipe_id: string }
  | {
      kind: 'changed';
      existing_recipe_id: string;
      existing_title: string;
      matched_by: 'recipe_id' | 'slug_and_title';
    };

export interface ImportPreviewRecipe {
  /** Posición de la receta dentro del envío; identifica la decisión en `applyImport`. */
  index: number;
  /** Solo en los cambios llegados de un ordenador: identifica el conflicto guardado. */
  sync_id?: string;
  card: RecipeCardItem;
  conflict: ImportConflictView;
}

export interface ImportPreview {
  import_token: string;
  bundle_title: string | null;
  shared_by: string | null;
  recipes: ImportPreviewRecipe[];
}

export type ImportPreviewOutcome =
  | { status: 'ready'; preview: ImportPreview }
  | { status: 'passphrase_required' }
  | { status: 'wrong_passphrase' };

/**
 * Qué hacer con cada receta de un envío:
 * - `save`: guardarla (receta nueva; si ya existe idéntica no se duplica).
 * - `save_as_family_variant`: conservar la local y guardar la recibida como variante.
 * - `update_existing`: sustituir la local; la versión anterior queda en el historial.
 * - `skip`: no importarla.
 */
export type ImportChoice = 'save' | 'save_as_family_variant' | 'update_existing' | 'skip';

export interface ImportDecision {
  index: number;
  choice: ImportChoice;
}

export interface ImportResult {
  /** Recetas escritas en el recetario (nuevas, variantes y actualizadas). */
  saved: RecipeCardItem[];
  saved_new: number;
  saved_as_variant: number;
  updated: number;
  /** Recetas que ya estaban con el mismo contenido y no se han duplicado. */
  already_present: number;
  skipped: number;
}

export interface LinkedBrowserView {
  channel_id: string;
  device_label: string;
  relay_base_url: string;
  paired_at_unix: number;
  last_synced_seq: number;
  revoked: boolean;
  /** El usuario lo ha desconectado, pero el servidor todavía no lo sabe. */
  revocation_pending: boolean;
}

export interface SyncPullResult {
  saved_new: number;
  already_present: number;
  conflicts_count: number;
  import_previews: ImportPreview[];
  revoked_channels: string[];
  updated_recipes: RecipeCardItem[];
  /** Cambios del ordenador que no han llegado. */
  skipped_deltas: number;
}

export interface CollaborativeMailboxView {
  box_id: string;
  invite_url: string;
  relay_base_url: string;
  created_at_unix: number;
  pending_count: number | null;
}

export interface MailboxUnreadableItem {
  item_id: string;
  reason: string;
}

export interface MailboxPickupPreview {
  box_id: string;
  preview: ImportPreview | null;
  unreadable_items: MailboxUnreadableItem[];
  total_fetched: number;
}

export interface RecetarioBackend {
  readonly runtimeKind: 'tauri' | 'wasm-pwa';
  /** Puede leer recetas de otras páginas web. Un navegador no lo permite. */
  readonly canImportLinks: boolean;
  /** Puede crear los archivos del libro para imprimir. */
  readonly canMakeBook: boolean;
  setup(): Promise<SetupState>;
  finishSetup(): Promise<void>;
  /** Cerrar la aplicación con huella, cara o código. Ausente en la web. */
  setLock?(enabled: boolean): Promise<void>;
  unlock?(): Promise<void>;
  /** Cierra la aplicación si la persona lo tiene activado; dice si ha quedado cerrada. */
  lockNow?(): Promise<boolean>;
  writtenFields(recipeId: string): Promise<WrittenRecipe>;
  /** Guarda una receta escrita a mano; con `recipeId`, corrige esa receta. */
  saveWrittenRecipe(fields: WrittenRecipe, recipeId: string | null): Promise<RecipeCardItem>;
  /** Repasa una receta sin guardarla. */
  reviewRecipe(fields: WrittenRecipe): Promise<RecipeReview>;
  applySuggestions(fields: WrittenRecipe, accepted: RecipeSuggestion[]): Promise<WrittenRecipe>;
  /** Campos para corregir un borrador que aún no está guardado. */
  draftFields(doc: RecipeDocV1): Promise<WrittenRecipe>;
  /** El borrador con los campos corregidos. No lo guarda. */
  rebuildDraft(fields: WrittenRecipe, doc: RecipeDocV1): Promise<RecipeDocV1>;
  /** Actualiza una receta existente con un `RecipeDocV1` completo, archivando la versión anterior. */
  updateRecipe(recipe: RecipeDocV1): Promise<RecipeCardItem>;
  deleteRecipe(recipeId: string): Promise<void>;
  /** Fija o borra la valoración familiar (1..5 estrellas) de una receta. */
  setFamilyRating(recipeId: string, rating: number | null): Promise<RecipeCardItem>;
  /** Suma 1 al contador de veces que se ha cocinado esta receta. */
  markCooked(recipeId: string): Promise<RecipeCardItem>;
  /** Dictar con la voz. Ausente en la web. */
  readonly dictation?: Dictation;
  /** Menú del móvil para enviar un texto. Ausente donde no existe. */
  shareText?(text: string): Promise<void>;
  /** Menú del móvil para guardar o enviar un archivo. Ausente donde se puede descargar. */
  shareFile?(filename: string, mimeType: string, bytesB64: string): Promise<void>;
  /** Guarda un archivo exportado de forma nativa en escritorio y devuelve la ruta guardada, o `null` si se cancela. */
  saveExportedFile?(filename: string, mimeType: string, bytesB64: string): Promise<string | null>;
  /** Lee un código QR de una foto, dada en píxeles grises. */
  readQrPhoto?(width: number, height: number, lumaB64: string): Promise<string>;
  listRecipes(): Promise<RecipeCardItem[]>;
  searchHybrid(query: string, quickFilter?: string | null): Promise<HybridSearchResponse>;
  /** Analiza texto pegado o leído de una foto y devuelve un borrador revisable sin guardar. */
  parseCapture(rawOcrText: string): Promise<ParsedRecipeDraft>;
  /** Lee el texto de una foto con el OCR del dispositivo. Ausente donde no hay OCR nativo (web o escritorio). */
  recognizePhoto?(jpegBase64: string): Promise<string>;
  /** Analiza una página web o código HTML y devuelve un borrador revisable sin guardar. */
  parseHtml(urlOrHtml: string): Promise<ParsedRecipeDraft>;
  /** Valida y guarda un borrador revisado en el recetario. */
  saveRecipe(
    doc: RecipeDocV1,
    sourceType: SourceType,
    extractionEngine?: ExtractionEngine,
  ): Promise<RecipeCardItem>;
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
  /** Exporta una copia completa de la base de datos y fotos (`.tar.zst` o `.tar.zst.enc`). */
  exportEncryptedBackup?(passphrase: string | null): Promise<{
    filename: string;
    bytes_b64: string;
    unique_blobs: number;
  }>;
  /** Restaura una copia de seguridad completa (`.tar.zst` o `.tar.zst.enc`), sustituyendo el recetario actual. */
  restoreBackup?(bytesB64: string, passphrase: string | null): Promise<BackupStatusView>;
  /** Cifra las recetas, sube el paquete al servidor y devuelve el enlace para enviar. */
  createShareLink(request: ShareLinkRequest): Promise<ShareLinkView>;
  /** Enlaces activos creados desde este dispositivo; con `recipeId`, solo los que incluyen esa receta. */
  listShareLinks(recipeId?: string | null): Promise<ShareLinkView[]>;
  /** Borra el paquete del servidor: el enlace deja de funcionar. */
  revokeShareLink(shareId: string): Promise<void>;
  /** `true` si un enlace creado ahora no se podrá anular después de cerrar la página. */
  forgetsShareLinksOnClose?(): boolean;
  /** Genera un archivo `.cocina`; con contraseña, solo se abre con ella. */
  exportCocinaFile(request: ShareRequest, passphrase: string | null): Promise<CocinaFileExport>;
  /** Genera el QR que contiene la receta completa (una sola receta, sin foto). */
  encodeOfflineQr(recipeId: string, sharedBy: string | null): Promise<OfflineQrView>;
  /** Abre un enlace, un QR o un archivo `.cocina` y compara cada receta con el recetario local. */
  previewImport(source: ImportSource): Promise<ImportPreviewOutcome>;
  /** Guarda las recetas elegidas. Las recetas sin decisión no se importan. */
  applyImport(importToken: string, decisions: ImportDecision[]): Promise<ImportResult>;
  createCollaborativeMailbox?(boxId: string): Promise<string>;
  /** Sin `checkPending` no usa la red: `pending_count` llega a `null`. */
  listMailboxes?(checkPending: boolean): Promise<CollaborativeMailboxView[]>;
  pickupMailbox?(boxId: string): Promise<MailboxPickupPreview>;
  discardMailboxItems?(boxId: string, itemIds: string[]): Promise<number>;
  submitToCollaborativeMailbox?(
    inviteUrl: string,
    recipe: RecipeDocV1,
  ): Promise<{ box_id: string; sealed_bytes: number }>;
  /**
   * Comprueba el código escrito. Devuelve la referencia que se usa como `qrUri` en
   * `requestWebPairing` y `pairWebQrSession`.
   */
  resolvePairingCode?(relayBaseUrl: string, code: string): Promise<string>;
  /** Devuelve un ticket si antes de vincular hay que preguntar en pantalla; `null` si no. */
  requestWebPairing?(qrUri: string): Promise<string | null>;
  pairWebQrSession?(
    relayBaseUrl: string,
    qrUri: string,
    deviceLabel: string,
    screenTicket: string | null,
  ): Promise<LinkedBrowserView>;
  listLinkedBrowsers?(): Promise<LinkedBrowserView[]>;
  revokeLinkedBrowser?(channelId: string): Promise<LinkedBrowserView>;
  pullLinkedBrowsersSync?(): Promise<SyncPullResult>;
  /** Cambios de ordenadores aún sin decidir, guardados en el móvil. No usa la red. */
  pendingSyncConflicts?(): Promise<ImportPreview[]>;

  // Buzones compartidos. Ausentes en la web. Los cambios de miembros necesitan conexión; poner,
  // corregir y quitar recetas, no.
  /** No usa la red. */
  listSpaces?(): Promise<SpaceView[]>;
  /** Usa la red. Después hay que volver a pedir los buzones, las recetas y los avisos. */
  syncSpaces?(): Promise<{ offline: boolean }>;
  createSpace?(name: string, myName: string): Promise<SpaceView>;
  renameSpace?(spaceId: string, name: string): Promise<void>;
  closeSpace?(spaceId: string): Promise<void>;
  leaveSpace?(spaceId: string): Promise<void>;
  /** Quita de la lista un buzón en el que ya no se está. */
  forgetSpace?(spaceId: string): Promise<void>;
  /** Silencia los avisos de recetas nuevas. */
  muteSpace?(spaceId: string, muted: boolean): Promise<void>;
  /** `text` puede ser el mensaje entero en el que venía el enlace. */
  previewSpaceInvite?(text: string): Promise<SpaceInvitePreview>;
  requestJoinSpace?(text: string, myName: string): Promise<SpaceView>;
  cancelJoinSpace?(spaceId: string): Promise<void>;
  spaceInviteLink?(spaceId: string): Promise<string>;
  /** Crea otro enlace; el anterior deja de servir. */
  renewSpaceInvite?(spaceId: string): Promise<string>;
  admitToSpace?(spaceId: string, memberId: string): Promise<void>;
  rejectFromSpace?(spaceId: string, memberId: string): Promise<void>;
  setSpaceAdmin?(spaceId: string, memberId: string, admin: boolean): Promise<void>;
  removeFromSpace?(spaceId: string, memberId: string): Promise<void>;
  putRecipeInSpace?(recipeId: string, spaceId: string): Promise<void>;
  retireRecipeFromSpace?(recipeId: string, spaceId: string): Promise<void>;
  /** Guarda una copia propia y devuelve su `id`. */
  saveSpaceRecipeCopy?(recipeId: string): Promise<string>;
  listNotices?(): Promise<SpaceNotice[]>;
  markNoticesSeen?(): Promise<void>;
}
