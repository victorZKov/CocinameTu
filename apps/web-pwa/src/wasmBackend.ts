import type {
  BackupStatusView,
  BindingType,
  BookChapterView,
  BookPreviewState,
  CocinaFileExport,
  CompiledBookDownload,
  DishCategory,
  ExtractionEngine,
  HybridSearchResponse,
  ImportDecision,
  ImportPreview,
  ImportPreviewOutcome,
  ImportResult,
  ImportSource,
  NutritionPerServingView,
  OfflineQrView,
  ParsedRecipeDraft,
  PrintQuoteView,
  RecetarioBackend,
  RecipeCardItem,
  RecipeDocV1,
  ScaledRecipe,
  SetupState,
  ShareLinkRequest,
  ShareLinkView,
  ShareRequest,
  SourceType,
  SubstitutionGoal,
  VariantSuggestionItem,
  RecipeReview,
  RecipeSuggestion,
  WrittenRecipe,
} from '@recetario/ui-shared';
import {
  getOrCreateDeviceWrapToken,
  readEncryptedVaultBytes,
  readSavedPersistenceMode,
  readSetupDone,
  savePersistenceMode,
  saveSetupDone,
  type WebPersistenceMode,
  wipeDeviceStorage,
  wipeSavedRecipes,
  writeEncryptedVaultBytes,
} from './deviceVault.js';
import seedData from './generated/catalog_seed.json';
import initWasm, {
  wasm_active_sync_channel_token,
  wasm_verify_channel_revocation,
  wasm_analyze_nutrition,
  wasm_apply_import,
  wasm_begin_qr_web_session,
  wasm_begin_typed_code_session,
  wasm_build_recipe_card_json,
  wasm_build_variant_recipe,
  wasm_apply_suggestions,
  wasm_build_written_recipe,
  wasm_review_recipe,
  wasm_classify_import_text,
  wasm_complete_qr_web_session,
  wasm_compute_book_metrics,
  wasm_decode_base64url,
  wasm_destroy_web_session,
  wasm_encode_offline_qr,
  wasm_export_cocina_file,
  wasm_import_cocina_file,
  wasm_import_recipe_from_html,
  wasm_increment_times_cooked,
  wasm_open_active_sync_delta,
  wasm_open_device_vault,
  wasm_open_share_link,
  wasm_parse_capture_draft,
  wasm_parse_html_draft,
  wasm_parse_ocr_recipe,
  wasm_preview_import,
  wasm_scale_recipe_json,
  wasm_search_recipes_json,
  wasm_seal_active_sync_delta,
  wasm_seal_device_vault,
  wasm_seal_recipe_for_mailbox,
  wasm_seal_share_link,
  wasm_set_family_rating,
  wasm_share_pack_cards,
  wasm_show_typed_code,
  wasm_suggest_variants,
  wasm_written_recipe_fields,
} from './wasm-pkg/wasm_web.js';

const CATALOG_JSON = JSON.stringify(seedData.foods);
const SUBSTITUTIONS_JSON = JSON.stringify(seedData.substitutions);

let wasmReadyPromise: Promise<void> | null = null;

export async function ensureWasmReady(): Promise<void> {
  if (!wasmReadyPromise) {
    const wasmAssetUrl = new URL('./wasm-pkg/wasm_web_bg.wasm', import.meta.url);
    wasmReadyPromise = initWasm({ module_or_path: wasmAssetUrl }).then(() => undefined);
  }
  return wasmReadyPromise;
}

export interface QrVisualSession {
  sessionId: string;
  qrUri: string;
  viewBoxSize: number;
  pathD: string;
  ttlSeconds: number;
  relayOnline: boolean;
}

/** Código para conectar el móvil sin hacer la foto. No se envía a ningún sitio: solo se muestra. */
export interface TypedCodeView {
  groups: string[];
  /** El código separado carácter a carácter, para el lector de pantalla. */
  spoken: string;
  ttlSeconds: number;
}

export interface PairedInfo {
  channelId: string;
  deviceLabel: string;
  skippedDeltas: number;
}

interface RawNutritionReport {
  per_serving: {
    kcal: number;
    protein_g: number;
    carbs_g: number;
    sugars_g: number;
    fat_g: number;
    saturated_fat_g: number;
    fiber_g: number;
    sodium_mg: number;
  };
  protein_ring_fraction: number;
  carbs_ring_fraction: number;
  fat_ring_fraction: number;
  protein_ring_ref_g: number;
  carbs_ring_ref_g: number;
  fat_ring_ref_g: number;
  allergens: string[];
  dietary_flags: string[];
  confidence_coverage: number;
}

/** Envío de recetas tal como lo intercambian TypeScript y `wasm-web` (`SharedPackView` en Rust). */
interface SharedPackJson {
  bundle_title: string | null;
  shared_by: string | null;
  exported_at: number;
  recipes: Array<{ doc: RecipeDocV1; cover_data_url: string | null }>;
}

/** Envío abierto desde un enlace, con una tarjeta por receta, para el visor público. */
export interface SharedPackCards {
  bundle_title: string | null;
  shared_by: string | null;
  recipes: RecipeCardItem[];
}

/** Salida de `wasm_seal_share_link`. */
interface SealedShareLink {
  opaque_blob_b64: string;
  fragment_key_b64: string;
  delete_secret_b64: string;
  delete_hash_b64: string;
  byte_length: number;
  public_hint_title: string | null;
  label: string;
  recipe_ids: string[];
  recipe_count: number;
}

/** Enlace creado desde esta web, con lo necesario para anularlo. */
interface StoredShareLink {
  view: ShareLinkView;
  deleteSecret: string;
  /** `true` si no había servidor al crearlo: solo se puede abrir en esta misma sesión. */
  sessionOnly: boolean;
}

type ClassifiedImportText =
  | { kind: 'offline_qr'; pack: SharedPackJson }
  | { kind: 'share_link'; origin: string; share_id: string; fragment_key: string };

type CocinaImportOutcome =
  | { status: 'ready'; pack: SharedPackJson }
  | { status: 'passphrase_required' }
  | { status: 'wrong_passphrase' };

/** Salida de `wasm_apply_import`: escrituras que hay que hacer sobre la lista de recetas. */
interface AppliedImport {
  writes: Array<{
    action: 'add' | 'replace';
    replaces_recipe_id: string | null;
    card: RecipeCardItem;
  }>;
  saved_new: number;
  saved_as_variant: number;
  updated: number;
  already_present: number;
  skipped: number;
}

const DEFAULT_SHARE_TTL_SECONDS = 90 * 24 * 60 * 60;
const MAX_PENDING_IMPORTS = 4;

/** Error que lanzan las funciones `wasm_*`: JSON `{ kind, detail }` de `WasmWebError`. */
interface WasmErrorShape {
  kind?: string;
  detail?: { kind?: string; existing_title?: string } | string;
}

function readWasmError(err: unknown): WasmErrorShape | null {
  if (typeof err !== 'string') return null;
  try {
    return JSON.parse(err) as WasmErrorShape;
  } catch {
    return null;
  }
}

/**
 * Convierte un fallo de `wasm-web` en un `Error` con una frase para el usuario. Los fallos que el
 * usuario puede entender tienen frase propia; para los demás se usa `fallback`.
 */
function wasmFailure(err: unknown, fallback: string): Error {
  if (err instanceof Error) return err;
  const parsed = readWasmError(err);
  const detail = typeof parsed?.detail === 'object' ? parsed.detail : null;

  if (parsed?.kind === 'unrecognized_import_text') {
    return new Error(
      'Ese texto no es un enlace de receta. Pega el enlace completo, tal como te lo enviaron.',
    );
  }
  if (parsed?.kind === 'import_conflict_unresolved' && detail?.existing_title) {
    return new Error(`Falta elegir qué hacer con «${detail.existing_title}».`);
  }
  if (parsed?.kind === 'web_url_import_unsupported') {
    return new Error(
      'En la versión web no se pueden descargar enlaces directamente. Pega el código HTML de la receta o usa la app instalada.',
    );
  }
  if (parsed?.kind === 'importer') {
    switch (detail?.kind) {
      case 'empty_html':
        return new Error('Pega el código HTML de la página con la receta.');
      case 'recipe_schema_not_found':
      case 'missing_title':
      case 'missing_ingredients':
      case 'missing_instructions':
        return new Error('No hemos encontrado una receta estructurada en ese código HTML.');
      default:
        break;
    }
  }
  if (parsed?.kind === 'crypto') {
    switch (detail?.kind) {
      case 'invalid_cocina_header':
        return new Error('Ese archivo no es un archivo de recetas de CocinameTu.');
      case 'invalid_offline_qr_payload':
        return new Error('Ese código no contiene una receta de CocinameTu.');
      case 'aead_authentication_failed':
      case 'integrity_hash_mismatch':
      case 'invalid_base64_url':
      case 'invalid_length':
        return new Error(
          'El enlace está incompleto o no es correcto. Pide que te lo envíen otra vez.',
        );
      case 'invalid_cover_image':
        return new Error(
          'No se ha podido preparar una de las fotos. Prueba a compartir las recetas sin foto.',
        );
      default:
        break;
    }
  }
  return new Error(fallback);
}

interface RawSubstitutionSuggestion {
  rule_id: string;
  target_goal: SubstitutionGoal;
  ingredient_id: string;
  ingredient_display_text: string;
  matched_food_id: string;
  replacement_food_id: string | null;
  replacement_name_es: string | null;
  suggested_grams: number | null;
  replacement_text_es: string;
  technique_note_es: string | null;
  fact_summary_es: string;
}

/** Estado observable del almacenamiento local de la PWA. */
export interface WebVaultState {
  persistenceMode: WebPersistenceMode;
  recipeCount: number;
  vaultCorruptOrUnreadable: boolean;
  lastPersistError: string | null;
}

const MAILBOX_OFFLINE =
  'No hay conexión con el servidor. Comprueba tu conexión a internet e inténtalo de nuevo.';
const MAILBOX_TOO_MANY = 'Demasiados intentos seguidos. Espera unos minutos y vuelve a intentarlo.';

export interface WasmPwaBackendDeps {
  ensureWasmReady: () => Promise<void>;
  readEncryptedVaultBytes: () => Promise<Uint8Array | null>;
  writeEncryptedVaultBytes: (bytes: Uint8Array) => Promise<void>;
  wipeSavedRecipes: () => Promise<void>;
  wipeDeviceStorage: () => Promise<void>;
  getOrCreateDeviceWrapToken: () => string;
  readSavedPersistenceMode: () => WebPersistenceMode;
  savePersistenceMode: (mode: WebPersistenceMode) => void;
  openDeviceVault: (token: string, encrypted: Uint8Array) => string;
  sealDeviceVault: (token: string, recipesJson: string, shareLinksJson: string) => Uint8Array;
  buildRecipeCardJson: (docJson: string, catalogJson: string) => string;
  parseOcrRecipe: (rawText: string, catalogJson: string) => string;
  buildWrittenRecipe: (fieldsJson: string, existingJson: string, catalogJson: string) => string;
  sealShareLink: (payloadJson: string) => string;
  sealRecipeForMailbox: (
    pubkey: Uint8Array,
    pkHash: string,
    boxId: string,
    recipeJson: string,
  ) => Uint8Array;
  destroyWebSession: () => void;
  decodeBase64Url: (input: string) => Uint8Array;
  fetchImpl: typeof fetch;
}

function defaultBackendDeps(): WasmPwaBackendDeps {
  return {
    ensureWasmReady,
    readEncryptedVaultBytes,
    writeEncryptedVaultBytes,
    wipeSavedRecipes,
    wipeDeviceStorage,
    getOrCreateDeviceWrapToken,
    readSavedPersistenceMode,
    savePersistenceMode,
    openDeviceVault: wasm_open_device_vault,
    sealDeviceVault: wasm_seal_device_vault,
    buildRecipeCardJson: wasm_build_recipe_card_json,
    parseOcrRecipe: wasm_parse_ocr_recipe,
    buildWrittenRecipe: wasm_build_written_recipe,
    sealShareLink: wasm_seal_share_link,
    sealRecipeForMailbox: wasm_seal_recipe_for_mailbox,
    destroyWebSession: wasm_destroy_web_session,
    decodeBase64Url: wasm_decode_base64url,
    fetchImpl: (...args) => fetch(...args),
  };
}

export class WasmPwaBackend implements RecetarioBackend {
  readonly runtimeKind = 'wasm-pwa' as const;
  readonly canImportLinks = false;
  readonly canMakeBook = false;
  private recipes: RecipeCardItem[] = [];
  private stateListeners = new Set<(state: WebVaultState) => void>();
  private readonly deps: WasmPwaBackendDeps;
  private vaultCorruptOrUnreadable = false;
  private unreadableVaultBytes: Uint8Array | null = null;
  private lastPersistError: string | null = null;
  /** Envíos cifrados creados sin servidor: solo se pueden abrir en esta misma sesión. */
  private localShares = new Map<string, Uint8Array>();
  /**
   * Enlaces creados, el más reciente primero. Con «Guardar mis recetas aquí» se guardan junto a las
   * recetas los que están en el servidor.
   */
  private shareLinks: StoredShareLink[] = [];
  /** Envíos abiertos y pendientes de guardar, por `import_token`. */
  private pendingImports = new Map<string, string>();
  /** Mientras se cambia el modo de guardado, el anterior, que es el que se sigue mostrando. */
  private modeBeforeChange: WebPersistenceMode | null = null;
  private wakeLockSentinel: WakeLockSentinel | null = null;
  private wakeLockActive = false;
  private cookingModeDesired = false;
  private visibilityListener: (() => void) | null = null;
  private lastBookPreview: BookPreviewState | null = null;
  private initialized = false;

  private persistenceMode: WebPersistenceMode;
  private linkedChannelId: string | null = null;
  private linkedDeviceLabel: string | null = null;
  private lastSyncedSeq = 0;

  constructor(deps: Partial<WasmPwaBackendDeps> = {}) {
    this.deps = { ...defaultBackendDeps(), ...deps };
    this.persistenceMode = this.deps.readSavedPersistenceMode();
    if (typeof window !== 'undefined') {
      window.addEventListener('pagehide', () => {
        if (this.persistenceMode === 'ephemeral_ram') {
          this.deps.destroyWebSession();
        }
      });
    }
  }

  getPersistenceMode(): WebPersistenceMode {
    return this.persistenceMode;
  }

  isVaultCorruptOrUnreadable(): boolean {
    return this.vaultCorruptOrUnreadable;
  }

  getVaultState(): WebVaultState {
    return {
      persistenceMode: this.modeBeforeChange ?? this.persistenceMode,
      recipeCount: this.recipes.length,
      vaultCorruptOrUnreadable: this.vaultCorruptOrUnreadable,
      lastPersistError: this.lastPersistError,
    };
  }

  subscribeState(listener: (state: WebVaultState) => void): () => void {
    this.stateListeners.add(listener);
    return () => {
      this.stateListeners.delete(listener);
    };
  }

  private notifyState(): void {
    const snapshot = this.getVaultState();
    for (const listener of this.stateListeners) {
      listener(snapshot);
    }
  }

  getLinkedSessionInfo(): { channelId: string | null; deviceLabel: string | null; lastSeq: number } {
    return {
      channelId: this.linkedChannelId,
      deviceLabel: this.linkedDeviceLabel,
      lastSeq: this.lastSyncedSeq,
    };
  }

  async setPersistenceMode(nextMode: WebPersistenceMode): Promise<void> {
    await this.ensureOpened();
    if (this.vaultCorruptOrUnreadable && nextMode === 'ephemeral_ram') {
      throw new Error(
        'Hay recetas guardadas antes que no se pueden abrir. Descarga una copia o empieza vacío antes de cambiar esta opción.',
      );
    }
    const previousMode = this.persistenceMode;
    this.persistenceMode = nextMode;
    this.modeBeforeChange = previousMode;
    try {
      if (nextMode === 'ephemeral_ram') {
        await this.deps.wipeSavedRecipes();
        this.lastPersistError = null;
      }
      await this.persistIfConfigured();
      this.modeBeforeChange = null;
    } catch (err) {
      this.modeBeforeChange = null;
      this.persistenceMode = previousMode;
      if (nextMode === 'ephemeral_ram') {
        // El borrado a medias pudo quitar la clave o la copia: se vuelven a guardar las recetas abiertas.
        await this.persistIfConfigured().catch(() => undefined);
      }
      this.notifyState();
      throw err;
    }
    this.deps.savePersistenceMode(nextMode);
    this.notifyState();
  }

  async retryOpenVault(): Promise<boolean> {
    this.initialized = false;
    await this.ensureOpened();
    return !this.vaultCorruptOrUnreadable;
  }

  async readRawUnreadableVaultBytes(): Promise<Uint8Array | null> {
    if (this.unreadableVaultBytes) {
      const copy = new Uint8Array(this.unreadableVaultBytes.byteLength);
      copy.set(this.unreadableVaultBytes);
      return copy;
    }
    return this.deps.readEncryptedVaultBytes();
  }

  async resetUnreadableVault(confirmed: boolean): Promise<void> {
    if (!confirmed) {
      throw new Error('Falta la confirmación para borrar las recetas guardadas.');
    }
    await this.deps.ensureWasmReady();
    await this.deps.wipeSavedRecipes();
    this.vaultCorruptOrUnreadable = false;
    this.unreadableVaultBytes = null;
    this.lastPersistError = null;
    this.initialized = true;
    await this.persistIfConfigured();
    this.notifyState();
  }

  private async ensureOpened(): Promise<void> {
    await this.deps.ensureWasmReady();
    if (this.initialized) return;
    this.initialized = true;

    if (this.persistenceMode === 'remember_encrypted') {
      const encrypted = await this.deps.readEncryptedVaultBytes();
      if (encrypted && encrypted.byteLength > 0) {
        try {
          const token = this.deps.getOrCreateDeviceWrapToken();
          const restored = JSON.parse(this.deps.openDeviceVault(token, encrypted)) as {
            recipes_json: string;
            share_links?: Array<{ view: ShareLinkView; delete_secret: string }>;
            needs_rewrite?: boolean;
          };
          const parsedRecipes = JSON.parse(restored.recipes_json) as RecipeCardItem[];
          if (Array.isArray(parsedRecipes)) {
            this.recipes = parsedRecipes;
            this.vaultCorruptOrUnreadable = false;
            this.unreadableVaultBytes = null;
            this.restoreShareLinks(restored.share_links ?? []);
            this.notifyState();
            if (restored.needs_rewrite) {
              // La copia anterior tenía la clave de la vinculación: se guarda otra vez sin ella.
              await this.persistIfConfigured().catch(() => undefined);
            }
            return;
          }
          this.vaultCorruptOrUnreadable = true;
          this.unreadableVaultBytes = encrypted;
          this.recipes = [];
          this.notifyState();
          return;
        } catch {
          // Proteger los bytes existentes: marcar la bóveda como ilegible sin sobrescribirla.
          this.vaultCorruptOrUnreadable = true;
          this.unreadableVaultBytes = encrypted;
          this.recipes = [];
          this.notifyState();
          return;
        }
      }
    }
    this.vaultCorruptOrUnreadable = false;
    this.unreadableVaultBytes = null;
    this.lastPersistError = null;
    this.notifyState();
  }

  private restoreShareLinks(saved: Array<{ view: ShareLinkView; delete_secret: string }>): void {
    const nowUnix = Math.floor(Date.now() / 1000);
    const known = new Set(this.shareLinks.map((link) => link.view.share_id));
    const restored = saved
      .filter((link) => link.view.expires_at_unix > nowUnix && !known.has(link.view.share_id))
      .map((link) => ({ view: link.view, deleteSecret: link.delete_secret, sessionOnly: false }));
    this.shareLinks = [...this.shareLinks, ...restored];
  }

  /** `true` si los enlaces que se creen ahora no se podrán anular después de cerrar la página. */
  forgetsShareLinksOnClose(): boolean {
    return this.persistenceMode === 'ephemeral_ram' || this.vaultCorruptOrUnreadable;
  }

  private async persistIfConfigured(): Promise<void> {
    if (this.persistenceMode !== 'remember_encrypted') return;
    if (this.vaultCorruptOrUnreadable) return;
    try {
      const token = this.deps.getOrCreateDeviceWrapToken();
      const serverLinks = this.shareLinks
        .filter((link) => !link.sessionOnly)
        .map((link) => ({ view: link.view, delete_secret: link.deleteSecret }));
      const encrypted = this.deps.sealDeviceVault(
        token,
        JSON.stringify(this.recipes),
        JSON.stringify(serverLinks),
      );
      await this.deps.writeEncryptedVaultBytes(encrypted);
      this.lastPersistError = null;
      this.notifyState();
    } catch {
      const message =
        'No se han podido guardar tus recetas en el almacenamiento de este navegador. El cambio sigue solo en memoria.';
      // Si falla al cambiar de modo, el error lo enseña quien pidió el cambio: una sola vez.
      if (this.modeBeforeChange === null) {
        this.lastPersistError = message;
        this.notifyState();
      }
      throw new Error(message);
    }
  }

  clearPersistError(): void {
    if (this.lastPersistError === null) return;
    this.lastPersistError = null;
    this.notifyState();
  }

  private buildRecipeCard(docJson: string): RecipeCardItem {
    return JSON.parse(this.deps.buildRecipeCardJson(docJson, CATALOG_JSON)) as RecipeCardItem;
  }

  async startQrWebSession(
    onPaired: (info: PairedInfo) => void,
    onExpired?: () => void,
  ): Promise<{ session: QrVisualSession; stopStream: () => void }> {
    await ensureWasmReady();
    const provisionalId = `qrs-${crypto.randomUUID().replace(/-/g, '').slice(0, 20)}`;
    const started = JSON.parse(wasm_begin_qr_web_session(provisionalId)) as {
      session_id: string;
      qr_uri: string;
      qr_view_box_size: number;
      qr_path_d: string;
      xwing_pubkey_b64: string;
    };

    let relayOnline = false;
    let ttlSeconds = 120;
    let stopStream = (): void => undefined;

    try {
      const resp = await fetch('/v1/qr/session', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          session_id: started.session_id,
          xwing_pubkey_b64: started.xwing_pubkey_b64,
        }),
      });
      if (resp.ok) {
        const reg = (await resp.json()) as { session_id: string; ttl_seconds: number };
        ttlSeconds = reg.ttl_seconds;
        relayOnline = true;
        stopStream = this.waitForPhone(started.session_id, onPaired, onExpired);
      }
    } catch {
      // Modo demo / offline sin relay en segundo plano: muestra igualmente el QR post-cuántico X-Wing real
    }

    return {
      session: {
        sessionId: started.session_id,
        qrUri: started.qr_uri,
        viewBoxSize: started.qr_view_box_size,
        pathD: started.qr_path_d,
        ttlSeconds,
        relayOnline,
      },
      stopStream,
    };
  }

  /**
   * Abre una sesión para conectar el móvil escribiendo un código. El código lo forma Wasm cuando el
   * servidor asigna su principio, y solo se devuelve si el servidor lo acepta: `code` es `null` si
   * no se puede usar.
   */
  async startTypedCodeSession(
    onPaired: (info: PairedInfo) => void,
    onExpired?: () => void,
  ): Promise<{ code: TypedCodeView | null; stopStream: () => void }> {
    const unavailable = { code: null, stopStream: (): void => undefined };
    await ensureWasmReady();
    const started = JSON.parse(wasm_begin_typed_code_session()) as {
      xwing_pubkey_b64: string;
      pk_hash_b64: string;
    };
    try {
      const created = await fetch('/v1/qr/code', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ xwing_pubkey_b64: started.xwing_pubkey_b64 }),
      });
      if (!created.ok) return unavailable;
      const session = (await created.json()) as {
        session_id: string;
        code_id: string;
        ttl_seconds: number;
      };
      const ready = JSON.parse(wasm_show_typed_code(started.pk_hash_b64, session.code_id)) as {
        groups: string[];
        spoken: string;
        approval_token_hash_b64: string;
      };
      const registered = await fetch(
        `/v1/qr/session/${encodeURIComponent(session.session_id)}/approval-token`,
        {
          method: 'PUT',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ approval_token_hash_b64: ready.approval_token_hash_b64 }),
        },
      );
      if (!registered.ok) return unavailable;
      return {
        code: { groups: ready.groups, spoken: ready.spoken, ttlSeconds: session.ttl_seconds },
        stopStream: this.waitForPhone(session.session_id, onPaired, onExpired),
      };
    } catch {
      return unavailable;
    }
  }

  /** Espera la aprobación del móvil. Devuelve la función que deja de esperar. */
  private waitForPhone(
    sessionId: string,
    onPaired: (info: PairedInfo) => void,
    onExpired?: () => void,
  ): () => void {
    const eventSource = new EventSource(
      `/v1/qr/session/${encodeURIComponent(sessionId)}/stream`,
    );
    eventSource.addEventListener('paired', (ev) => {
      eventSource.close();
      void (async () => {
        try {
          const data = JSON.parse((ev as MessageEvent<string>).data) as {
            channel_id: string;
            sealed_handshake_b64: string;
          };
          const rawHandshake = wasm_decode_base64url(data.sealed_handshake_b64);
          const paired = JSON.parse(
            wasm_complete_qr_web_session(rawHandshake),
          ) as { channel_id: string; device_label: string };
          this.linkedChannelId = paired.channel_id;
          this.linkedDeviceLabel = paired.device_label;
          this.lastSyncedSeq = 0;
          await this.ensureOpened();
          const pulled = await this.pullEncryptedSyncDeltas();
          await this.persistIfConfigured();
          // Quien conecta su móvil ya contestó allí al asistente.
          saveSetupDone();
          onPaired({
            channelId: paired.channel_id,
            deviceLabel: paired.device_label,
            skippedDeltas: pulled.skippedDeltas,
          });
        } catch {
          onExpired?.();
        }
      })();
    });

    eventSource.addEventListener('expired', () => {
      eventSource.close();
      onExpired?.();
    });
    return () => eventSource.close();
  }

  async pullEncryptedSyncDeltas(): Promise<{ appliedDeltas: number; skippedDeltas: number; revoked: boolean }> {
    await this.ensureOpened();
    if (!this.linkedChannelId) return { appliedDeltas: 0, skippedDeltas: 0, revoked: false };

    // El servidor solo entrega los bloques a quien presenta el token del canal. Sin sesión
    // vinculada en Wasm no hay token y no se pide nada.
    let syncToken: string;
    try {
      syncToken = wasm_active_sync_channel_token();
    } catch {
      return { appliedDeltas: 0, skippedDeltas: 0, revoked: false };
    }
    const resp = await fetch(
      `/v1/sync/${encodeURIComponent(this.linkedChannelId)}?after_seq=${this.lastSyncedSeq}`,
      { headers: { 'x-sync-token': syncToken } },
    );
    if (resp.status === 410) {
      // Los datos locales solo se borran si el servidor prueba que el móvil anuló la vinculación.
      // Un 410 sin esa prueba se trata como un fallo de sincronización y no borra nada.
      if (!(await this.revocationIsProven(resp))) return { appliedDeltas: 0, skippedDeltas: 0, revoked: false };
      await this.logoutAndWipeLocalData();
      return { appliedDeltas: 0, skippedDeltas: 0, revoked: true };
    }
    if (!resp.ok) return { appliedDeltas: 0, skippedDeltas: 0, revoked: false };

    const payload = (await resp.json()) as {
      latest_seq: number;
      deltas: Array<{ seq: number; blob_b64: string }>;
    };

    let applied = 0;
    let skipped = 0;
    for (const item of payload.deltas) {
      const opaque = wasm_decode_base64url(item.blob_b64);
      const deltaJson = wasm_open_active_sync_delta(opaque);
      const delta = JSON.parse(deltaJson) as {
        sequence: number;
        upserted_recipes: Array<{ recipe: RecipeDocV1 }>;
        deleted_recipe_ids: string[];
        rejected?: boolean;
        skipped?: number;
      };
      skipped += delta.skipped ?? 0;

      const deletedSet = new Set(delta.deleted_recipe_ids);
      this.recipes = this.recipes.filter((r) => !deletedSet.has(r.doc.id));

      for (const up of delta.upserted_recipes) {
        const card = this.buildRecipeCard(JSON.stringify(up.recipe));
        const idx = this.recipes.findIndex((r) => r.doc.id === card.doc.id);
        if (idx >= 0) this.recipes[idx] = card;
        else this.recipes = [card, ...this.recipes];
      }
      this.lastSyncedSeq = Math.max(this.lastSyncedSeq, item.seq);
      applied += delta.rejected ? 0 : 1;
    }

    if (applied > 0) {
      await this.persistIfConfigured();
      this.notifyState();
    }
    return { appliedDeltas: applied, skippedDeltas: skipped, revoked: false };
  }

  private async pushSyncDeltaIfLinked(
    upserted: RecipeDocV1[],
    deletedIds: string[] = [],
  ): Promise<void> {
    if (!this.linkedChannelId || upserted.length + deletedIds.length === 0) return;
    try {
      const deltaPayload = {
        exported_at_unix: Math.floor(Date.now() / 1000),
        upserted_recipes: upserted.map((recipe) => ({ recipe, cover_webp: null })),
        deleted_recipe_ids: deletedIds,
      };
      const opaque = wasm_seal_active_sync_delta(JSON.stringify(deltaPayload));
      const copy = new Uint8Array(opaque.byteLength);
      copy.set(opaque);
      const resp = await fetch(`/v1/sync/${encodeURIComponent(this.linkedChannelId)}`, {
        method: 'POST',
        headers: {
          'content-type': 'application/octet-stream',
          'x-sync-token': wasm_active_sync_channel_token(),
        },
        body: copy.buffer,
      });
      if (resp.status === 410) {
        if (await this.revocationIsProven(resp)) await this.logoutAndWipeLocalData();
        return;
      }
    } catch {
      // Operación offline tolerante a fallos de red
    }
  }

  /**
   * `true` solo si una respuesta 410 del canal trae el secreto con el que el móvil anuló la
   * vinculación. La comparación con el hash recibido al vincular se hace en Wasm.
   */
  private async revocationIsProven(resp: Response): Promise<boolean> {
    try {
      const body = (await resp.json()) as { revoke_secret_b64?: unknown };
      return (
        typeof body.revoke_secret_b64 === 'string' &&
        wasm_verify_channel_revocation(body.revoke_secret_b64)
      );
    } catch {
      return false;
    }
  }

  async logoutAndWipeLocalData(): Promise<void> {
    this.deps.destroyWebSession();
    this.linkedChannelId = null;
    this.linkedDeviceLabel = null;
    this.lastSyncedSeq = 0;
    this.recipes = [];
    this.vaultCorruptOrUnreadable = false;
    this.unreadableVaultBytes = null;
    this.lastPersistError = null;
    this.localShares.clear();
    this.shareLinks = [];
    this.pendingImports.clear();
    this.lastBookPreview = null;
    this.initialized = false;
    try {
      await this.deps.wipeDeviceStorage();
    } finally {
      this.persistenceMode = this.deps.readSavedPersistenceMode();
      this.notifyState();
    }
  }

  async listRecipes(): Promise<RecipeCardItem[]> {
    await this.ensureOpened();
    return [...this.recipes];
  }

  async setup(): Promise<SetupState> {
    return { done: readSetupDone(), lock: false, locked: false, way: null };
  }

  async finishSetup(): Promise<void> {
    saveSetupDone();
  }

  async writtenFields(recipeId: string): Promise<WrittenRecipe> {
    await this.ensureOpened();
    const found = this.recipes.find((r) => r.doc.id === recipeId);
    if (!found) throw new Error('No encontramos esa receta.');
    return JSON.parse(wasm_written_recipe_fields(JSON.stringify(found.doc))) as WrittenRecipe;
  }

  async reviewRecipe(fields: WrittenRecipe): Promise<RecipeReview> {
    await this.deps.ensureWasmReady();
    return JSON.parse(wasm_review_recipe(JSON.stringify(fields), CATALOG_JSON)) as RecipeReview;
  }

  async applySuggestions(
    fields: WrittenRecipe,
    accepted: RecipeSuggestion[],
  ): Promise<WrittenRecipe> {
    await this.deps.ensureWasmReady();
    return JSON.parse(
      wasm_apply_suggestions(JSON.stringify(fields), JSON.stringify(accepted)),
    ) as WrittenRecipe;
  }

  async draftFields(doc: RecipeDocV1): Promise<WrittenRecipe> {
    await this.deps.ensureWasmReady();
    return JSON.parse(wasm_written_recipe_fields(JSON.stringify(doc))) as WrittenRecipe;
  }

  async rebuildDraft(fields: WrittenRecipe, doc: RecipeDocV1): Promise<RecipeDocV1> {
    await this.deps.ensureWasmReady();
    try {
      return JSON.parse(
        this.deps.buildWrittenRecipe(JSON.stringify(fields), JSON.stringify(doc), CATALOG_JSON),
      ) as RecipeDocV1;
    } catch (err) {
      throw wasmFailure(err, 'No se ha podido guardar. Revisa el nombre, los ingredientes y los pasos.');
    }
  }

  async saveWrittenRecipe(fields: WrittenRecipe, recipeId: string | null): Promise<RecipeCardItem> {
    await this.ensureOpened();
    const previous = this.recipes.find((r) => r.doc.id === recipeId);
    let docJson: string;
    try {
      docJson = this.deps.buildWrittenRecipe(
        JSON.stringify(fields),
        previous ? JSON.stringify(previous.doc) : '',
        CATALOG_JSON,
      );
    } catch (err) {
      throw wasmFailure(err, 'No se ha podido guardar. Revisa el nombre, los ingredientes y los pasos.');
    }
    const built = this.buildRecipeCard(docJson);
    let card = built;
    if (previous) {
      card = {
        ...previous,
        doc: built.doc,
        slug: built.slug,
        total_minutes: built.total_minutes,
        dietary_flags: built.dietary_flags,
      };
      this.recipes = this.recipes.map((r) => (r === previous ? card : r));
    } else {
      this.recipes = [card, ...this.recipes];
    }
    await this.persistIfConfigured();
    this.notifyState();
    await this.pushSyncDeltaIfLinked([card.doc]);
    return card;
  }

  async deleteRecipe(recipeId: string): Promise<void> {
    await this.ensureOpened();
    this.recipes = this.recipes.filter((r) => r.doc.id !== recipeId);
    await this.persistIfConfigured();
    this.notifyState();
    await this.pushSyncDeltaIfLinked([], [recipeId]);
  }

  async updateRecipe(recipe: RecipeDocV1): Promise<RecipeCardItem> {
    await this.ensureOpened();
    const previous = this.recipes.find((r) => r.doc.id === recipe.id);
    if (!previous) {
      throw new Error('No encontramos esa receta.');
    }
    let built: RecipeCardItem;
    try {
      built = this.buildRecipeCard(JSON.stringify(recipe));
    } catch (err) {
      throw wasmFailure(err, 'Los datos de la receta no son válidos.');
    }
    const updated: RecipeCardItem = {
      ...previous,
      doc: built.doc,
      slug: built.slug,
      total_minutes: built.total_minutes,
      dietary_flags: built.dietary_flags,
    };
    this.recipes = this.recipes.map((r) => (r.doc.id === recipe.id ? updated : r));
    await this.persistIfConfigured();
    await this.pushSyncDeltaIfLinked([updated.doc]);
    return updated;
  }

  async setFamilyRating(recipeId: string, rating: number | null): Promise<RecipeCardItem> {
    await this.ensureOpened();
    const found = this.recipes.find((r) => r.doc.id === recipeId);
    if (!found) {
      throw new Error('No encontramos esa receta.');
    }
    let updated: RecipeCardItem;
    try {
      updated = JSON.parse(
        wasm_set_family_rating(JSON.stringify(found), rating ?? undefined),
      ) as RecipeCardItem;
    } catch (err) {
      throw wasmFailure(err, 'La valoración debe estar entre 1 y 5 estrellas.');
    }
    this.recipes = this.recipes.map((r) => (r.doc.id === recipeId ? updated : r));
    await this.persistIfConfigured();
    return updated;
  }

  async markCooked(recipeId: string): Promise<RecipeCardItem> {
    await this.ensureOpened();
    const found = this.recipes.find((r) => r.doc.id === recipeId);
    if (!found) {
      throw new Error('No encontramos esa receta.');
    }
    let updated: RecipeCardItem;
    try {
      updated = JSON.parse(wasm_increment_times_cooked(JSON.stringify(found))) as RecipeCardItem;
    } catch (err) {
      throw wasmFailure(err, 'No se ha podido apuntar que la has cocinado.');
    }
    this.recipes = this.recipes.map((r) => (r.doc.id === recipeId ? updated : r));
    await this.persistIfConfigured();
    return updated;
  }

  async searchHybrid(query: string): Promise<HybridSearchResponse> {
    await this.ensureOpened();
    const t0 = performance.now();
    const docsJson = JSON.stringify(this.recipes.map((r) => r.doc));
    const res = JSON.parse(wasm_search_recipes_json(docsJson, query, CATALOG_JSON)) as {
      matched_ids: string[];
      max_minutes: number | null;
      category: DishCategory | null;
      min_spicy: number | null;
      dietary_flags: string[];
    };
    const idSet = new Set(res.matched_ids);
    const filtered = this.recipes.filter((r) => idSet.has(r.doc.id));

    return {
      items: filtered,
      detected_filters: {
        max_minutes: res.max_minutes,
        category: res.category,
        min_spicy: res.min_spicy,
        dietary_flags: res.dietary_flags,
      },
      elapsed_ms: performance.now() - t0,
    };
  }

  async parseCapture(rawOcrText: string): Promise<ParsedRecipeDraft> {
    await this.ensureOpened();
    try {
      return JSON.parse(wasm_parse_capture_draft(rawOcrText, CATALOG_JSON)) as ParsedRecipeDraft;
    } catch (err) {
      throw wasmFailure(
        err,
        'No encontramos los ingredientes ni los pasos. Escribe «Ingredientes» antes de la lista y «Preparación» antes de los pasos.',
      );
    }
  }

  async parseHtml(urlOrHtml: string): Promise<ParsedRecipeDraft> {
    await this.ensureOpened();
    try {
      return JSON.parse(wasm_parse_html_draft(urlOrHtml, CATALOG_JSON)) as ParsedRecipeDraft;
    } catch (err) {
      throw wasmFailure(err, 'No hemos encontrado una receta en ese código HTML.');
    }
  }

  async saveRecipe(
    doc: RecipeDocV1,
    _sourceType: SourceType,
    _extractionEngine?: ExtractionEngine,
  ): Promise<RecipeCardItem> {
    await this.ensureOpened();
    let card: RecipeCardItem;
    try {
      card = this.buildRecipeCard(JSON.stringify(doc));
    } catch (err) {
      throw wasmFailure(err, 'Los datos de la receta no son válidos.');
    }
    this.recipes = [card, ...this.recipes];
    await this.persistIfConfigured();
    this.notifyState();
    await this.pushSyncDeltaIfLinked([card.doc]);
    return card;
  }

  /** Ingredientes de una receta escrita para otro número de personas. No abre el recetario. */
  async ingredientsFor(fields: WrittenRecipe, people: number): Promise<string[]> {
    await this.deps.ensureWasmReady();
    const docJson = this.deps.buildWrittenRecipe(JSON.stringify(fields), '', CATALOG_JSON);
    const scaled = JSON.parse(wasm_scale_recipe_json(docJson, people)) as ScaledRecipe;
    return scaled.ingredients.map((entry) => entry.item.display_text);
  }

  async scaleRecipe(recipe: RecipeDocV1, targetServings: number): Promise<ScaledRecipe> {
    await this.ensureOpened();
    const clamped = Math.max(1, Math.min(100, Math.round(targetServings)));
    const scaledJson = wasm_scale_recipe_json(JSON.stringify(recipe), clamped);
    return JSON.parse(scaledJson) as ScaledRecipe;
  }

  async analyzeNutrition(recipe: RecipeDocV1): Promise<NutritionPerServingView> {
    await this.ensureOpened();
    const raw = JSON.parse(
      wasm_analyze_nutrition(JSON.stringify(recipe), CATALOG_JSON),
    ) as RawNutritionReport;
    const badges = raw.dietary_flags.map((f) => {
      if (f === 'gluten_free') return '100 % Sin gluten';
      if (f === 'lactose_free') return '100 % Sin lactosa';
      if (f === 'egg_free') return 'Sin huevo';
      return f;
    });
    return {
      kcal: raw.per_serving.kcal,
      protein_g: raw.per_serving.protein_g,
      carbs_g: raw.per_serving.carbs_g,
      sugars_g: raw.per_serving.sugars_g,
      fat_g: raw.per_serving.fat_g,
      saturated_fat_g: raw.per_serving.saturated_fat_g,
      fiber_g: raw.per_serving.fiber_g,
      sodium_mg: raw.per_serving.sodium_mg,
      protein_ring_fraction: raw.protein_ring_fraction,
      carbs_ring_fraction: raw.carbs_ring_fraction,
      fat_ring_fraction: raw.fat_ring_fraction,
      protein_ring_ref_g: raw.protein_ring_ref_g,
      carbs_ring_ref_g: raw.carbs_ring_ref_g,
      fat_ring_ref_g: raw.fat_ring_ref_g,
      allergens: raw.allergens,
      dietary_badges: badges,
      confidence_coverage: raw.confidence_coverage,
    };
  }

  async suggestVariants(
    recipe: RecipeDocV1,
    goal: SubstitutionGoal,
  ): Promise<VariantSuggestionItem[]> {
    await this.ensureOpened();
    const rawList = JSON.parse(
      wasm_suggest_variants(
        JSON.stringify(recipe),
        goal,
        CATALOG_JSON,
        SUBSTITUTIONS_JSON,
      ),
    ) as RawSubstitutionSuggestion[];

    return rawList.map((s) => ({
      rule_id: s.rule_id,
      goal: s.target_goal,
      ingredient_id: s.ingredient_id,
      ingredient_text: s.ingredient_display_text,
      matched_food_id: s.matched_food_id,
      replacement_food_id: s.replacement_food_id,
      replacement_name_es: s.replacement_name_es,
      suggested_grams: s.suggested_grams,
      replacement_text_es: s.replacement_text_es,
      technique_note_es: s.technique_note_es,
      attribution_note_es: s.fact_summary_es,
    }));
  }

  async saveVariantAsNewRecipe(
    baseRecipe: RecipeDocV1,
    goal: SubstitutionGoal,
    suggestions: VariantSuggestionItem[],
  ): Promise<RecipeCardItem> {
    await this.ensureOpened();
    const variantJson = wasm_build_variant_recipe(
      JSON.stringify(baseRecipe),
      goal,
      JSON.stringify(suggestions),
      CATALOG_JSON,
    );
    const card: RecipeCardItem = {
      ...this.buildRecipeCard(variantJson),
      variant_of_recipe_id: baseRecipe.id,
    };
    this.recipes = [card, ...this.recipes];
    await this.persistIfConfigured();
    this.notifyState();
    await this.pushSyncDeltaIfLinked([card.doc]);
    return card;
  }

  async attachPhotoDataUrl(recipeId: string, dataUrl: string): Promise<RecipeCardItem> {
    await this.ensureOpened();
    let updated: RecipeCardItem | null = null;
    this.recipes = this.recipes.map((r) => {
      if (r.doc.id === recipeId) {
        updated = { ...r, cover_data_url: dataUrl };
        return updated;
      }
      return r;
    });
    await this.persistIfConfigured();
    this.notifyState();
    if (!updated) {
      throw new Error('No encontramos esa receta.');
    }
    return updated;
  }

  private async acquireScreenWakeLock(): Promise<boolean> {
    if (typeof navigator === 'undefined' || !('wakeLock' in navigator) || !navigator.wakeLock) {
      this.wakeLockActive = false;
      this.wakeLockSentinel = null;
      return false;
    }
    if (this.wakeLockSentinel && !this.wakeLockSentinel.released) {
      this.wakeLockActive = true;
      return true;
    }
    try {
      const sentinel = await navigator.wakeLock.request('screen');
      if (!this.cookingModeDesired) {
        await sentinel.release().catch(() => undefined);
        this.wakeLockSentinel = null;
        this.wakeLockActive = false;
        return false;
      }
      this.wakeLockSentinel = sentinel;
      this.wakeLockActive = true;
      sentinel.addEventListener(
        'release',
        () => {
          if (this.wakeLockSentinel === sentinel) {
            this.wakeLockSentinel = null;
            this.wakeLockActive = false;
          }
        },
        { once: true },
      );
      return true;
    } catch {
      this.wakeLockSentinel = null;
      this.wakeLockActive = false;
      return false;
    }
  }

  async setCookingWakeLock(enabled: boolean): Promise<boolean> {
    this.cookingModeDesired = enabled;
    if (!enabled) {
      if (this.visibilityListener && typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', this.visibilityListener);
        this.visibilityListener = null;
      }
      const sentinel = this.wakeLockSentinel;
      this.wakeLockSentinel = null;
      this.wakeLockActive = false;
      if (sentinel) {
        try {
          await sentinel.release();
        } catch {
          // El navegador ya liberó el bloqueo previamente
        }
      }
      return false;
    }

    if (typeof navigator === 'undefined' || !('wakeLock' in navigator) || !navigator.wakeLock) {
      this.wakeLockActive = false;
      return false;
    }

    if (!this.visibilityListener && typeof document !== 'undefined') {
      this.visibilityListener = () => {
        if (this.cookingModeDesired && document.visibilityState === 'visible') {
          void this.acquireScreenWakeLock();
        }
      };
      document.addEventListener('visibilitychange', this.visibilityListener);
    }

    return this.acquireScreenWakeLock();
  }

  async previewBookStudio(
    spec: Pick<
      BookPreviewState,
      | 'title'
      | 'subtitle'
      | 'dedication'
      | 'binding_type'
      | 'trim_size'
      | 'paper_ppi'
      | 'template_style'
    >,
    chaptersOverride?: BookChapterView[],
  ): Promise<BookPreviewState> {
    await this.ensureOpened();
    const chapters: BookChapterView[] =
      chaptersOverride && chaptersOverride.length > 0
        ? chaptersOverride
        : [
            {
              title: 'Recetas de casa',
              subtitle: 'Todas tus recetas',
              recipe_ids: this.recipes.map((r) => r.doc.id),
            },
          ];
    const metrics = JSON.parse(
      wasm_compute_book_metrics(
        this.recipes.length,
        spec.paper_ppi,
        spec.binding_type,
      ),
    ) as {
      estimated_pages: number;
      spine_width_mm: number;
      gutter_mm: number;
    };

    const preview: BookPreviewState = {
      ...spec,
      estimated_pages: metrics.estimated_pages,
      spine_width_mm: metrics.spine_width_mm,
      gutter_mm: metrics.gutter_mm,
      chapters,
      audited_photos: 0,
      minimum_observed_dpi: null,
      all_photos_pass_dpi: true,
      dpi_warnings: [],
    };
    this.lastBookPreview = preview;
    return preview;
  }

  async compileBookPdfs(): Promise<CompiledBookDownload> {
    throw new Error(
      'El libro solo se puede descargar desde la aplicación de CocinameTu, no desde la web.',
    );
  }

  async quotePrintOrder(
    pageCount: number,
    bindingType: BindingType,
    copies: number,
  ): Promise<PrintQuoteView> {
    const preview = this.lastBookPreview;
    const trimSize =
      preview?.trim_size === 'compact_a5'
        ? '148x210mm'
        : preview?.trim_size === 'square_210x210'
          ? '210x210mm'
          : '170x240mm';
    const paperPpi = preview?.paper_ppi ?? 400;
    const effectivePages = Math.max(16, Math.round(pageCount || preview?.estimated_pages || 16));
    const effectiveBinding = bindingType ?? preview?.binding_type ?? 'hardcover';
    const localeCountry =
      typeof navigator !== 'undefined' && typeof navigator.language === 'string'
        ? (/[-_]([A-Za-z]{2})\b/.exec(navigator.language)?.[1]?.toUpperCase() ?? 'ES')
        : 'ES';

    let resp: Response;
    try {
      resp = await fetch('/v1/print/quote', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          page_count: effectivePages,
          trim_size: trimSize,
          binding_type: effectiveBinding,
          paper_ppi: paperPpi,
          copies: Math.max(1, Math.round(copies)),
          country_code: localeCountry,
          postal_code: '',
        }),
      });
    } catch {
      throw new Error(
        'No hay conexión con el servidor para calcular el presupuesto de impresión. Comprueba tu conexión e inténtalo de nuevo.',
      );
    }

    if (resp.status === 400) {
      throw new Error('Los datos físicos del libro no son válidos para calcular el presupuesto.');
    }
    if (resp.status === 429) {
      throw new Error('Has pedido demasiados presupuestos seguidos. Espera un minuto y prueba otra vez.');
    }
    if (resp.status === 503) {
      throw new Error('El servicio de presupuesto de impresión no está disponible en este servidor.');
    }
    if (!resp.ok) {
      throw new Error(
        'El servidor no ha podido calcular el presupuesto de impresión. Inténtalo de nuevo en unos minutos.',
      );
    }
    return (await resp.json()) as PrintQuoteView;
  }

  async getBackupStatus(): Promise<BackupStatusView> {
    await this.ensureOpened();
    return {
      runtime_label:
        this.persistenceMode === 'remember_encrypted'
          ? 'Web cocinametu.es · Recetas guardadas en este navegador'
          : 'Web cocinametu.es · Sesión Efímera en RAM (zeroize)',
      local_ai_status: this.linkedChannelId
        ? `Vinculado E2EE (${this.linkedDeviceLabel ?? this.linkedChannelId})`
        : 'Motor Rust en WebAssembly · Post-Cuántico X-Wing',
      biometric_available: false,
      wake_lock_active: this.wakeLockActive,
      last_backup_iso: null,
      active_recipes_count: this.recipes.length,
      mailbox_invite_url: null,
    };
  }

  // --- Compartir e importar recetas (Fase 7) ---

  private currentOrigin(): string {
    return typeof window !== 'undefined' ? window.location.origin : 'https://cocinametu.es';
  }

  /** Reúne las recetas pedidas en el formato de envío. Las fotos llegan ya reducidas en `covers`. */
  private buildSharePack(request: ShareRequest): SharedPackJson {
    if (request.recipe_ids.length === 0) {
      throw new Error('Elige al menos una receta para compartir.');
    }
    const recipes = request.recipe_ids.map((id) => {
      const found = this.recipes.find((r) => r.doc.id === id);
      if (!found) {
        throw new Error(
          'Una de las recetas ya no está en tu recetario. Cierra esta ventana y vuelve a abrirla.',
        );
      }
      return { doc: found.doc, cover_data_url: request.covers[id] ?? null };
    });
    return {
      bundle_title: request.bundle_title,
      shared_by: request.shared_by,
      exported_at: Math.floor(Date.now() / 1000),
      recipes,
    };
  }

  /** Recetas locales con lo que `wasm-web` necesita para detectar duplicados y variantes. */
  private localRecipesJson(): string {
    return JSON.stringify(
      this.recipes.map((r) => ({
        doc: r.doc,
        variant_of_recipe_id: r.variant_of_recipe_id ?? null,
      })),
    );
  }

  /**
   * Sube un envío cifrado. Devuelve `null` si en este origen no hay servidor de envíos (por ejemplo,
   * al probar la web sin el relay): el envío queda entonces solo en esta sesión.
   */
  private async uploadShare(sealed: SealedShareLink): Promise<{
    id: string;
    expires_at_unix: number;
    revocable: boolean;
    public_hint_title: string | null;
  } | null> {
    const params = new URLSearchParams({ delete_hash: sealed.delete_hash_b64 });
    const rawOpaque = this.deps.decodeBase64Url(sealed.opaque_blob_b64);
    const copy = new Uint8Array(rawOpaque.byteLength);
    copy.set(rawOpaque);

    const formData = new FormData();
    formData.append(
      'blob',
      new Blob([copy.buffer], { type: 'application/octet-stream' }),
      'share.bin',
    );
    if (sealed.public_hint_title) {
      formData.append('public_hint_title', sealed.public_hint_title);
    }

    let resp: Response;
    try {
      resp = await this.deps.fetchImpl(`/v1/share?${params.toString()}`, {
        method: 'POST',
        body: formData,
      });
    } catch {
      throw new Error(
        'No hay conexión con el servidor. Comprueba tu conexión a internet o usa el archivo, que no la necesita.',
      );
    }
    if (resp.status === 404 || resp.status === 405) {
      return null;
    }
    if (resp.status === 413) {
      throw new Error('El envío ocupa demasiado. Prueba con menos recetas o sin fotos.');
    }
    if (resp.status === 429) {
      throw new Error('Has creado muchos enlaces seguidos. Espera un minuto y vuelve a intentarlo.');
    }
    if (resp.status === 507) {
      throw new Error(
        'El servidor no tiene espacio libre ahora mismo. Inténtalo más tarde o usa el archivo.',
      );
    }
    if (!resp.ok) {
      throw new Error('El servidor no ha podido guardar el envío. Inténtalo de nuevo en unos minutos.');
    }
    const created = (await resp.json()) as {
      id: string;
      expires_at_unix: number;
      revocable: boolean;
      public_hint_title?: string | null;
    };
    return {
      id: created.id,
      expires_at_unix: created.expires_at_unix,
      revocable: created.revocable,
      public_hint_title: created.public_hint_title ?? null,
    };
  }

  async createShareLink(request: ShareLinkRequest): Promise<ShareLinkView> {
    await this.ensureOpened();
    const pack = this.buildSharePack(request);
    let sealed: SealedShareLink;
    try {
      sealed = JSON.parse(
        this.deps.sealShareLink(JSON.stringify({ pack, public_preview: request.public_preview })),
      ) as SealedShareLink;
    } catch (err) {
      throw wasmFailure(err, 'No se ha podido preparar el envío.');
    }

    const uploaded = await this.uploadShare(sealed);
    const nowUnix = Math.floor(Date.now() / 1000);
    const shareId = uploaded?.id ?? `local-${crypto.randomUUID().replace(/-/g, '')}`;
    if (!uploaded) {
      this.localShares.set(shareId, this.deps.decodeBase64Url(sealed.opaque_blob_b64));
    }

    const view: ShareLinkView = {
      share_id: shareId,
      share_url: `${this.currentOrigin()}/s/${shareId}#${sealed.fragment_key_b64}`,
      label: uploaded ? sealed.label : `${sealed.label} (solo en este navegador)`,
      recipe_ids: sealed.recipe_ids,
      recipe_count: sealed.recipe_count,
      public_hint_title: uploaded?.public_hint_title ?? null,
      created_at_unix: nowUnix,
      expires_at_unix: uploaded?.expires_at_unix ?? nowUnix + DEFAULT_SHARE_TTL_SECONDS,
      can_revoke: uploaded?.revocable ?? true,
    };
    this.shareLinks = [
      { view, deleteSecret: sealed.delete_secret_b64, sessionOnly: !uploaded },
      ...this.shareLinks,
    ];
    // Si no se puede guardar, el aviso de error ya sale y el enlace creado se entrega igualmente.
    await this.persistIfConfigured().catch(() => undefined);
    return { ...view };
  }

  async listShareLinks(recipeId?: string | null): Promise<ShareLinkView[]> {
    await this.ensureOpened();
    const nowUnix = Math.floor(Date.now() / 1000);
    this.shareLinks = this.shareLinks.filter((link) => link.view.expires_at_unix > nowUnix);
    return this.shareLinks
      .filter((link) => !recipeId || link.view.recipe_ids.includes(recipeId))
      .map((link) => ({ ...link.view }));
  }

  async revokeShareLink(shareId: string): Promise<void> {
    await this.ensureOpened();
    const link = this.shareLinks.find((l) => l.view.share_id === shareId);
    if (!link) return;

    if (!link.sessionOnly) {
      let resp: Response;
      try {
        resp = await fetch(`/v1/share/${encodeURIComponent(shareId)}`, {
          method: 'DELETE',
          headers: { 'x-delete-secret': link.deleteSecret },
        });
      } catch {
        throw new Error(
          'No hay conexión con el servidor. El enlace sigue activo: vuelve a intentarlo cuando tengas conexión.',
        );
      }
      // 404: el envío ya no está en el servidor (caducó o ya se anuló); se trata como anulado.
      if (resp.status === 403) {
        throw new Error('El servidor no permite anular este enlace desde este navegador.');
      }
      if (!resp.ok && resp.status !== 404) {
        throw new Error('El servidor no ha podido anular el enlace. Inténtalo de nuevo en unos minutos.');
      }
    }
    this.localShares.delete(shareId);
    this.shareLinks = this.shareLinks.filter((l) => l.view.share_id !== shareId);
    await this.persistIfConfigured().catch(() => undefined);
  }

  async exportCocinaFile(
    request: ShareRequest,
    passphrase: string | null,
  ): Promise<CocinaFileExport> {
    await this.ensureOpened();
    const pack = this.buildSharePack(request);
    try {
      return JSON.parse(
        wasm_export_cocina_file(JSON.stringify(pack), passphrase ?? undefined),
      ) as CocinaFileExport;
    } catch (err) {
      throw wasmFailure(err, 'No se ha podido crear el archivo.');
    }
  }

  async encodeOfflineQr(recipeId: string, sharedBy: string | null): Promise<OfflineQrView> {
    await this.ensureOpened();
    const found = this.recipes.find((r) => r.doc.id === recipeId);
    if (!found) {
      throw new Error('Esa receta ya no está en tu recetario.');
    }
    try {
      return JSON.parse(
        wasm_encode_offline_qr(JSON.stringify(found.doc), sharedBy ?? undefined),
      ) as OfflineQrView;
    } catch (err) {
      throw wasmFailure(err, 'No se ha podido crear el código.');
    }
  }

  /** Descarga el contenido cifrado de un enlace. Primero mira los envíos creados en esta sesión. */
  private async fetchShareBlob(origin: string, shareId: string): Promise<Uint8Array> {
    const sessionCopy = this.localShares.get(shareId);
    if (sessionCopy) return sessionCopy;

    const sameOrigin = origin === this.currentOrigin();
    let resp: Response;
    try {
      resp = await fetch(`${sameOrigin ? '' : origin}/v1/share/${encodeURIComponent(shareId)}`);
    } catch {
      throw new Error(
        sameOrigin
          ? 'No hay conexión con el servidor. Comprueba tu conexión a internet.'
          : 'Ese enlace es de otro servidor y no se puede abrir desde aquí. Ábrelo directamente en el navegador.',
      );
    }
    // Un servidor de archivos sin relay responde con la página HTML en vez de con el envío.
    const servedPage = (resp.headers.get('content-type') ?? '').startsWith('text/html');
    if (resp.status === 404 || resp.status === 410 || (resp.ok && servedPage)) {
      throw new Error('Ese enlace ya no existe: ha caducado o quien lo creó lo ha anulado.');
    }
    if (!resp.ok) {
      throw new Error('El servidor no ha podido entregar el envío. Inténtalo de nuevo en unos minutos.');
    }
    return new Uint8Array(await resp.arrayBuffer());
  }

  /** Abre el envío de la ruta pública `/s/{id}#clave` y lo devuelve como tarjetas para mostrarlo. */
  async decryptPublicShareRoute(shareId: string, fragmentKey: string): Promise<SharedPackCards> {
    await this.ensureOpened();
    const blob = await this.fetchShareBlob(this.currentOrigin(), shareId);
    try {
      const packJson = wasm_open_share_link(blob, fragmentKey);
      return JSON.parse(wasm_share_pack_cards(packJson, CATALOG_JSON)) as SharedPackCards;
    } catch (err) {
      throw wasmFailure(err, 'No se ha podido abrir el envío.');
    }
  }

  async previewImport(source: ImportSource): Promise<ImportPreviewOutcome> {
    await this.ensureOpened();
    let packJson: string;

    if (source.kind === 'cocina_file') {
      let outcome: CocinaImportOutcome;
      try {
        outcome = JSON.parse(
          wasm_import_cocina_file(source.bytes_b64, source.passphrase ?? undefined),
        ) as CocinaImportOutcome;
      } catch (err) {
        throw wasmFailure(err, 'No se ha podido abrir el archivo. Puede que esté dañado.');
      }
      if (outcome.status !== 'ready') {
        return { status: outcome.status };
      }
      packJson = JSON.stringify(outcome.pack);
    } else {
      let classified: ClassifiedImportText;
      try {
        classified = JSON.parse(wasm_classify_import_text(source.text)) as ClassifiedImportText;
      } catch (err) {
        throw wasmFailure(err, 'No se ha podido leer ese texto.');
      }
      if (classified.kind === 'offline_qr') {
        packJson = JSON.stringify(classified.pack);
      } else {
        const blob = await this.fetchShareBlob(classified.origin, classified.share_id);
        try {
          packJson = wasm_open_share_link(blob, classified.fragment_key);
        } catch (err) {
          throw wasmFailure(err, 'No se ha podido abrir el envío.');
        }
      }
    }

    let preview: Omit<ImportPreview, 'import_token'>;
    try {
      preview = JSON.parse(
        wasm_preview_import(packJson, this.localRecipesJson(), CATALOG_JSON),
      ) as Omit<ImportPreview, 'import_token'>;
    } catch (err) {
      throw wasmFailure(err, 'No se han podido leer las recetas del envío.');
    }

    const importToken = `imp-${crypto.randomUUID()}`;
    while (this.pendingImports.size >= MAX_PENDING_IMPORTS) {
      const oldest = this.pendingImports.keys().next().value;
      if (oldest === undefined) break;
      this.pendingImports.delete(oldest);
    }
    this.pendingImports.set(importToken, packJson);
    return { status: 'ready', preview: { import_token: importToken, ...preview } };
  }

  async applyImport(importToken: string, decisions: ImportDecision[]): Promise<ImportResult> {
    await this.ensureOpened();
    const packJson = this.pendingImports.get(importToken);
    if (!packJson) {
      throw new Error('Estas recetas ya no están disponibles. Vuelve a abrir el enlace o el archivo.');
    }

    let applied: AppliedImport;
    try {
      applied = JSON.parse(
        wasm_apply_import(packJson, JSON.stringify(decisions), this.localRecipesJson(), CATALOG_JSON),
      ) as AppliedImport;
    } catch (err) {
      throw wasmFailure(err, 'No se han podido guardar las recetas.');
    }

    const saved: RecipeCardItem[] = [];
    for (const write of applied.writes) {
      const local =
        write.action === 'replace'
          ? this.recipes.find((r) => r.doc.id === write.replaces_recipe_id)
          : undefined;
      if (local) {
        // Actualizar: se sustituye la receta y se conserva lo que es del recetario local.
        const card: RecipeCardItem = {
          ...write.card,
          times_cooked: local.times_cooked,
          family_rating: local.family_rating,
          cover_data_url: write.card.cover_data_url ?? local.cover_data_url,
        };
        this.recipes = this.recipes.map((r) => (r === local ? card : r));
        saved.push(card);
      } else {
        this.recipes = [write.card, ...this.recipes];
        saved.push(write.card);
      }
    }
    this.pendingImports.delete(importToken);

    if (saved.length > 0) {
      await this.persistIfConfigured();
      this.notifyState();
      await this.pushSyncDeltaIfLinked(saved.map((card) => card.doc));
    }
    return {
      saved,
      saved_new: applied.saved_new,
      saved_as_variant: applied.saved_as_variant,
      updated: applied.updated,
      already_present: applied.already_present,
      skipped: applied.skipped,
    };
  }

  /** Clave pública del buzón. Falla si la invitación está incompleta o el buzón ya no existe. */
  private async mailboxPubkey(boxId: string, pkHash: string): Promise<Uint8Array> {
    if (!pkHash) {
      throw new Error(
        'A la invitación le falta una parte. Pide que te la envíen otra vez completa.',
      );
    }
    let resp: Response;
    try {
      resp = await this.deps.fetchImpl(`/v1/mailbox/${encodeURIComponent(boxId)}/pubkey`);
    } catch {
      throw new Error(MAILBOX_OFFLINE);
    }
    if (resp.status === 400 || resp.status === 404 || resp.status === 410) {
      throw new Error('Esa invitación ya no funciona. Pide otra a quien prepara el libro.');
    }
    if (resp.status === 429) throw new Error(MAILBOX_TOO_MANY);
    if (!resp.ok) {
      throw new Error('El servidor no responde bien ahora. Inténtalo de nuevo en unos minutos.');
    }
    return new Uint8Array(await resp.arrayBuffer());
  }

  /** Comprueba que la invitación sirve antes de que nadie escriba la receta. */
  async checkMailboxInvite(boxId: string, pkHash: string): Promise<void> {
    await this.deps.ensureWasmReady();
    await this.mailboxPubkey(boxId, pkHash);
  }

  /** Cifra una receta escrita para quien creó el buzón y la deja en él. No la guarda aquí. */
  async sendToMailbox(
    boxId: string,
    pkHash: string,
    fields: WrittenRecipe,
    sender: string,
  ): Promise<{ title: string }> {
    await this.deps.ensureWasmReady();
    const name = sender.trim();
    const signed = name
      ? {
          ...fields,
          note: [`Receta de ${name}.`, fields.note.trim()].filter(Boolean).join('\n'),
        }
      : fields;
    let docJson: string;
    try {
      docJson = this.deps.buildWrittenRecipe(JSON.stringify(signed), '', CATALOG_JSON);
    } catch (err) {
      throw wasmFailure(
        err,
        'No se ha podido enviar. Revisa el nombre, los ingredientes y los pasos.',
      );
    }
    const pubkey = await this.mailboxPubkey(boxId, pkHash);
    let sealed: Uint8Array;
    try {
      sealed = this.deps.sealRecipeForMailbox(pubkey, pkHash, boxId, docJson);
    } catch {
      // La clave del servidor no es la de la invitación: no se envía nada.
      throw new Error(
        'La invitación no coincide con el buzón. No se ha enviado nada: pide una invitación nueva.',
      );
    }

    let resp: Response;
    try {
      resp = await this.deps.fetchImpl(`/v1/mailbox/${encodeURIComponent(boxId)}/items`, {
        method: 'POST',
        headers: { 'content-type': 'application/octet-stream' },
        body: new Uint8Array(sealed).buffer,
      });
    } catch {
      throw new Error(MAILBOX_OFFLINE);
    }
    if (resp.status === 404 || resp.status === 410) {
      throw new Error('Esa invitación ya no funciona. Pide otra a quien prepara el libro.');
    }
    if (resp.status === 413) {
      throw new Error('La receta es demasiado larga para enviarla. Acórtala un poco.');
    }
    if (resp.status === 429) throw new Error(MAILBOX_TOO_MANY);
    if (resp.status === 507) {
      throw new Error(
        'El buzón está lleno. Avisa a quien te ha invitado para que recoja las recetas y prueba otra vez.',
      );
    }
    if (!resp.ok) {
      throw new Error(
        'El servidor no ha podido guardar la receta en el buzón. Inténtalo de nuevo en unos minutos.',
      );
    }
    return { title: (JSON.parse(docJson) as RecipeDocV1).title };
  }
}
