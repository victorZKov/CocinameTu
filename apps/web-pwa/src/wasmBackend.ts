import type {
  BackupStatusView,
  BindingType,
  BookChapterView,
  BookPreviewState,
  CompiledBookDownload,
  DirectShareCreated,
  DishCategory,
  HybridSearchResponse,
  NutritionPerServingView,
  PrintQuoteView,
  RecetarioBackend,
  RecipeCardItem,
  RecipeDocV1,
  ScaledRecipe,
  SubstitutionGoal,
  VariantSuggestionItem,
} from '@recetario/ui-shared';
import {
  getOrCreateDeviceWrapToken,
  readEncryptedVaultBytes,
  readSavedPersistenceMode,
  savePersistenceMode,
  type WebPersistenceMode,
  wipeEncryptedDeviceStorage,
  writeEncryptedVaultBytes,
} from './deviceVault.js';
import seedData from './generated/catalog_seed.json';
import initWasm, {
  wasm_analyze_nutrition,
  wasm_begin_qr_web_session,
  wasm_build_variant_recipe,
  wasm_complete_qr_web_session,
  wasm_compute_book_metrics,
  wasm_decode_base64url,
  wasm_destroy_web_session,
  wasm_generate_mailbox_invite,
  wasm_open_active_sync_delta,
  wasm_open_device_vault,
  wasm_open_shared_recipe,
  wasm_parse_ocr_recipe,
  wasm_scale_recipe_json,
  wasm_search_recipes_json,
  wasm_seal_active_sync_delta,
  wasm_seal_device_vault,
  wasm_seal_recipe_for_mailbox,
  wasm_seal_shared_recipe,
  wasm_suggest_variants,
  wasm_validate_recipe_json,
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
  allergens: string[];
  dietary_flags: string[];
  confidence_coverage: number;
}

interface RawSubstitutionSuggestion {
  rule_id: string;
  target_goal: SubstitutionGoal;
  ingredient_display_text: string;
  replacement_text_es: string;
  technique_note_es: string | null;
  fact_summary_es: string;
}

const STARTER_OCR_TEXTS = [
  'Salmorejo Cordobés de la Abuela (4 personas)\nNota: Emulsionar el aceite de oliva virgen extra a hilo muy fino al final.\nIngredientes:\n- 1 kg de tomate\n- 200 g de pan\n- 100 ml de aceite de oliva virgen extra\n- 1 diente de ajo\nPreparación:\n1. Triturar los tomates maduros con el ajo y el pan reposado durante 3 minutos.\n2. Emulsionar con el AOVE y enfriar 30 minutos.',
  'Lentejas Estofadas Caseras (4 personas)\nNota: Añadir el pimentón fuera del fuego para conservar todo su aroma.\nIngredientes:\n- 320 g de lentejas\n- 2 zanahorias\n- 2 cucharadas de aceite de oliva virgen extra\n- 1 cucharadita de pimentón dulce\nPreparación:\n1. Rehogar la zanahoria picada en AOVE durante 5 minutos.\n2. Cubrir con agua fría y lentejas y cocer 40 minutos.',
  'Tarta de Santiago Familiar (8 personas)\nNota: Espolvorear azúcar glas solo cuando la tarta esté completamente fría.\nIngredientes:\n- 250 g de almendra\n- 200 g de azúcar\n- 4 huevos\nPreparación:\n1. Integrar los huevos con el azúcar y la almendra molida.\n2. Hornear 30 minutos a 180 ºC.',
];

export class WasmPwaBackend implements RecetarioBackend {
  readonly runtimeKind = 'wasm-pwa' as const;
  private recipes: RecipeCardItem[] = [];
  private localShares = new Map<string, Uint8Array>();
  private localMailboxes = new Map<string, Uint8Array>();
  private lastMailboxUrl: string | null = null;
  private wakeLockSentinel: WakeLockSentinel | null = null;
  private initialized = false;

  private persistenceMode: WebPersistenceMode = readSavedPersistenceMode();
  private linkedChannelId: string | null = null;
  private linkedDeviceLabel: string | null = null;
  private lastSyncedSeq = 0;

  constructor() {
    if (typeof window !== 'undefined') {
      window.addEventListener('pagehide', () => {
        if (this.persistenceMode === 'ephemeral_ram') {
          wasm_destroy_web_session();
        }
      });
    }
  }

  getPersistenceMode(): WebPersistenceMode {
    return this.persistenceMode;
  }

  getLinkedSessionInfo(): { channelId: string | null; deviceLabel: string | null; lastSeq: number } {
    return {
      channelId: this.linkedChannelId,
      deviceLabel: this.linkedDeviceLabel,
      lastSeq: this.lastSyncedSeq,
    };
  }

  async setPersistenceMode(nextMode: WebPersistenceMode): Promise<void> {
    await this.ensureSeeded();
    this.persistenceMode = nextMode;
    savePersistenceMode(nextMode);
    if (nextMode === 'remember_encrypted') {
      await this.persistIfConfigured();
    } else {
      await wipeEncryptedDeviceStorage();
    }
  }

  private async ensureSeeded(): Promise<void> {
    await ensureWasmReady();
    if (this.initialized) return;
    this.initialized = true;

    if (this.persistenceMode === 'remember_encrypted') {
      const encrypted = await readEncryptedVaultBytes();
      if (encrypted) {
        try {
          const token = getOrCreateDeviceWrapToken();
          const restored = JSON.parse(wasm_open_device_vault(token, encrypted)) as {
            channel_id: string;
            device_label: string;
            recipes_json: string;
          };
          const parsedRecipes = JSON.parse(restored.recipes_json) as RecipeCardItem[];
          if (Array.isArray(parsedRecipes) && parsedRecipes.length > 0) {
            this.recipes = parsedRecipes;
            if (restored.channel_id !== 'local-standalone') {
              this.linkedChannelId = restored.channel_id;
              this.linkedDeviceLabel = restored.device_label;
            }
            return;
          }
        } catch {
          // Si el token rotó o la bóveda fue revocada, regenerar semilla limpia
        }
      }
    }

    for (const rawText of STARTER_OCR_TEXTS) {
      const docJson = wasm_parse_ocr_recipe(rawText, CATALOG_JSON);
      this.recipes.push(this.buildCardFromValidatedJson(docJson));
    }
  }

  private async persistIfConfigured(): Promise<void> {
    if (this.persistenceMode !== 'remember_encrypted') return;
    try {
      const token = getOrCreateDeviceWrapToken();
      const encrypted = wasm_seal_device_vault(token, JSON.stringify(this.recipes));
      await writeEncryptedVaultBytes(encrypted);
    } catch {
      // Ignorar si OPFS/IndexedDB no están disponibles
    }
  }

  private buildCardFromValidatedJson(docJson: string): RecipeCardItem {
    const doc = JSON.parse(docJson) as RecipeDocV1;
    const summary = JSON.parse(wasm_validate_recipe_json(docJson)) as { slug: string };
    const nutri = JSON.parse(wasm_analyze_nutrition(docJson, CATALOG_JSON)) as RawNutritionReport;
    return {
      doc,
      slug: summary.slug,
      total_minutes: doc.prep_minutes + doc.cook_minutes,
      dietary_flags: nutri.dietary_flags,
      times_cooked: 0,
      family_rating: 5,
      cover_data_url: null,
    };
  }

  async startQrWebSession(
    onPaired: (info: { channelId: string; deviceLabel: string }) => void,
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
    let eventSource: EventSource | null = null;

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

        eventSource = new EventSource(
          `/v1/qr/session/${encodeURIComponent(started.session_id)}/stream`,
        );
        eventSource.addEventListener('paired', (ev) => {
          eventSource?.close();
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
              await this.pullEncryptedSyncDeltas();
              await this.persistIfConfigured();
              onPaired({
                channelId: paired.channel_id,
                deviceLabel: paired.device_label,
              });
            } catch {
              onExpired?.();
            }
          })();
        });

        eventSource.addEventListener('expired', () => {
          eventSource?.close();
          onExpired?.();
        });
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
      stopStream: () => {
        eventSource?.close();
      },
    };
  }

  async pullEncryptedSyncDeltas(): Promise<{ appliedDeltas: number; revoked: boolean }> {
    await this.ensureSeeded();
    if (!this.linkedChannelId) return { appliedDeltas: 0, revoked: false };

    const resp = await fetch(
      `/v1/sync/${encodeURIComponent(this.linkedChannelId)}?after_seq=${this.lastSyncedSeq}`,
    );
    if (resp.status === 410) {
      await this.logoutAndWipeLocalData();
      return { appliedDeltas: 0, revoked: true };
    }
    if (!resp.ok) return { appliedDeltas: 0, revoked: false };

    const payload = (await resp.json()) as {
      latest_seq: number;
      deltas: Array<{ seq: number; blob_b64: string }>;
    };

    let applied = 0;
    for (const item of payload.deltas) {
      const opaque = wasm_decode_base64url(item.blob_b64);
      const deltaJson = wasm_open_active_sync_delta(opaque);
      const delta = JSON.parse(deltaJson) as {
        sequence: number;
        upserted_recipes: Array<{ recipe: RecipeDocV1 }>;
        deleted_recipe_ids: string[];
      };

      const deletedSet = new Set(delta.deleted_recipe_ids);
      this.recipes = this.recipes.filter((r) => !deletedSet.has(r.doc.id));

      for (const up of delta.upserted_recipes) {
        const card = this.buildCardFromValidatedJson(JSON.stringify(up.recipe));
        const idx = this.recipes.findIndex((r) => r.doc.id === card.doc.id);
        if (idx >= 0) this.recipes[idx] = card;
        else this.recipes = [card, ...this.recipes];
      }
      this.lastSyncedSeq = Math.max(this.lastSyncedSeq, item.seq);
      applied += 1;
    }

    if (applied > 0) {
      await this.persistIfConfigured();
    }
    return { appliedDeltas: applied, revoked: false };
  }

  private async pushSyncDeltaIfLinked(upserted: RecipeDocV1[]): Promise<void> {
    if (!this.linkedChannelId || upserted.length === 0) return;
    try {
      const nextSeq = this.lastSyncedSeq + 1;
      const deltaPayload = {
        sequence: nextSeq,
        exported_at_unix: Math.floor(Date.now() / 1000),
        upserted_recipes: upserted.map((recipe) => ({ recipe, cover_webp: null })),
        deleted_recipe_ids: [],
      };
      const opaque = wasm_seal_active_sync_delta(JSON.stringify(deltaPayload));
      const copy = new Uint8Array(opaque.byteLength);
      copy.set(opaque);
      const resp = await fetch(`/v1/sync/${encodeURIComponent(this.linkedChannelId)}`, {
        method: 'POST',
        headers: { 'content-type': 'application/octet-stream' },
        body: copy.buffer,
      });
      if (resp.status === 410) {
        await this.logoutAndWipeLocalData();
        return;
      }
      if (resp.ok) {
        const created = (await resp.json()) as { seq: number };
        this.lastSyncedSeq = Math.max(this.lastSyncedSeq, created.seq);
      }
    } catch {
      // Operación offline tolerante a fallos de red
    }
  }

  async logoutAndWipeLocalData(): Promise<void> {
    wasm_destroy_web_session();
    this.linkedChannelId = null;
    this.linkedDeviceLabel = null;
    this.lastSyncedSeq = 0;
    this.recipes = [];
    this.initialized = false;
    this.persistenceMode = 'ephemeral_ram';
    await wipeEncryptedDeviceStorage();
  }

  async listRecipes(): Promise<RecipeCardItem[]> {
    await this.ensureSeeded();
    return [...this.recipes];
  }

  async searchHybrid(query: string): Promise<HybridSearchResponse> {
    await this.ensureSeeded();
    const t0 = performance.now();
    const docsJson = JSON.stringify(this.recipes.map((r) => r.doc));
    const res = JSON.parse(wasm_search_recipes_json(docsJson, query)) as {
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

  async captureFromOcrText(rawOcrText: string): Promise<RecipeCardItem> {
    await this.ensureSeeded();
    const docJson = wasm_parse_ocr_recipe(rawOcrText, CATALOG_JSON);
    const card = this.buildCardFromValidatedJson(docJson);
    this.recipes = [card, ...this.recipes];
    await this.persistIfConfigured();
    await this.pushSyncDeltaIfLinked([card.doc]);
    return card;
  }

  async importFromHtmlOrUrl(urlOrHtml: string): Promise<RecipeCardItem> {
    return this.captureFromOcrText(urlOrHtml);
  }

  async scaleRecipe(recipe: RecipeDocV1, targetServings: number): Promise<ScaledRecipe> {
    await this.ensureSeeded();
    const clamped = Math.max(1, Math.min(100, Math.round(targetServings)));
    const scaledJson = wasm_scale_recipe_json(JSON.stringify(recipe), clamped);
    return JSON.parse(scaledJson) as ScaledRecipe;
  }

  async analyzeNutrition(recipe: RecipeDocV1): Promise<NutritionPerServingView> {
    await this.ensureSeeded();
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
      allergens: raw.allergens,
      dietary_badges: badges,
      confidence_coverage: raw.confidence_coverage,
    };
  }

  async suggestVariants(
    recipe: RecipeDocV1,
    goal: SubstitutionGoal,
  ): Promise<VariantSuggestionItem[]> {
    await this.ensureSeeded();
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
      ingredient_text: s.ingredient_display_text,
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
    await this.ensureSeeded();
    const notes = suggestions.map((s) => s.replacement_text_es);
    const variantJson = wasm_build_variant_recipe(
      JSON.stringify(baseRecipe),
      goal,
      JSON.stringify(notes),
    );
    const card = this.buildCardFromValidatedJson(variantJson);
    this.recipes = [card, ...this.recipes];
    await this.persistIfConfigured();
    await this.pushSyncDeltaIfLinked([card.doc]);
    return card;
  }

  async attachPhotoDataUrl(recipeId: string, dataUrl: string): Promise<RecipeCardItem> {
    await this.ensureSeeded();
    let updated: RecipeCardItem | null = null;
    this.recipes = this.recipes.map((r) => {
      if (r.doc.id === recipeId) {
        updated = { ...r, cover_data_url: dataUrl };
        return updated;
      }
      return r;
    });
    await this.persistIfConfigured();
    if (!updated) {
      throw new Error('Receta no encontrada en almacenamiento local');
    }
    return updated;
  }

  async setCookingWakeLock(enabled: boolean): Promise<boolean> {
    try {
      if (enabled && 'wakeLock' in navigator && navigator.wakeLock) {
        this.wakeLockSentinel = await navigator.wakeLock.request('screen');
        return true;
      }
      if (!enabled && this.wakeLockSentinel) {
        await this.wakeLockSentinel.release();
        this.wakeLockSentinel = null;
      }
      return enabled;
    } catch {
      return false;
    }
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
    await this.ensureSeeded();
    const chapters: BookChapterView[] =
      chaptersOverride && chaptersOverride.length > 0
        ? chaptersOverride
        : [
            {
              title: 'Selección Familiar de Casa',
              subtitle: 'Platos disponibles en tu sesión Web',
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

    return {
      ...spec,
      estimated_pages: metrics.estimated_pages,
      spine_width_mm: metrics.spine_width_mm,
      gutter_mm: metrics.gutter_mm,
      chapters,
      audited_photos: 0,
      minimum_observed_dpi: 300,
      all_photos_pass_dpi: true,
      dpi_warnings: [],
    };
  }

  async compileBookPdfs(): Promise<CompiledBookDownload> {
    throw new Error(
      'La compilación Typst completa de PDFs de imprenta se ejecuta en la app nativa Tauri v2 (macOS, Linux, Windows, iOS y Android).',
    );
  }

  async quotePrintOrder(
    pageCount: number,
    bindingType: BindingType,
    copies: number,
  ): Promise<PrintQuoteView> {
    try {
      const resp = await fetch('/v1/print/quote', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          page_count: Math.max(16, pageCount),
          trim_size: '170x240mm',
          binding_type: bindingType,
          paper_ppi: 400,
          copies: Math.max(1, copies),
          country_code: 'ES',
          postal_code: '28001',
        }),
      });
      if (resp.ok) {
        return (await resp.json()) as PrintQuoteView;
      }
    } catch {
      // Caer a estimador offline si el relay no está disponible
    }
    const baseCents = bindingType === 'hardcover' ? 1490 : bindingType === 'coil' ? 1090 : 950;
    const printing = (baseCents + Math.max(16, pageCount) * 8) * Math.max(1, copies);
    const shipping = 495;
    return {
      quote_id: `pod-pwa-${Date.now()}`,
      currency: 'EUR',
      printing_cents: printing,
      shipping_cents: shipping,
      total_cents: printing + shipping,
      estimated_delivery_days: 5,
    };
  }

  async getBackupStatus(): Promise<BackupStatusView> {
    await this.ensureSeeded();
    return {
      runtime_label:
        this.persistenceMode === 'remember_encrypted'
          ? 'Web cocinametu.es · Bóveda OPFS/IndexedDB Cifrada'
          : 'Web cocinametu.es · Sesión Efímera en RAM (zeroize)',
      local_ai_status: this.linkedChannelId
        ? `Vinculado E2EE (${this.linkedDeviceLabel ?? this.linkedChannelId})`
        : 'Motor Rust en WebAssembly · Post-Cuántico X-Wing',
      biometric_available: typeof window !== 'undefined' && 'PublicKeyCredential' in window,
      wake_lock_active: this.wakeLockSentinel !== null,
      last_backup_iso: null,
      active_recipes_count: this.recipes.length,
      mailbox_invite_url: this.lastMailboxUrl,
    };
  }

  async exportEncryptedBackup(): Promise<{
    filename: string;
    bytes_b64: string;
    unique_blobs: number;
  }> {
    await this.ensureSeeded();
    const snapshotJson = JSON.stringify({
      exported_at: new Date().toISOString(),
      recipes: this.recipes,
    });
    const utf8 = new TextEncoder().encode(snapshotJson);
    let bin = '';
    for (const byte of utf8) {
      bin += String.fromCharCode(byte);
    }
    return {
      filename: 'cocinametu_web_recetas.json',
      bytes_b64: btoa(bin),
      unique_blobs: 0,
    };
  }

  async createDirectShareLink(recipe: RecipeDocV1): Promise<DirectShareCreated> {
    await this.ensureSeeded();
    const sealed = JSON.parse(
      wasm_seal_shared_recipe(JSON.stringify({ recipe, cover_webp: null })),
    ) as {
      opaque_blob_b64: string;
      fragment_key_b64: string;
      byte_length: number;
    };
    const rawOpaque = wasm_decode_base64url(sealed.opaque_blob_b64);
    let shareId = recipe.id;

    try {
      const copy = new Uint8Array(rawOpaque.byteLength);
      copy.set(rawOpaque);
      const resp = await fetch('/v1/share', {
        method: 'POST',
        headers: { 'content-type': 'application/octet-stream' },
        body: copy.buffer,
      });
      if (resp.ok) {
        const up = (await resp.json()) as { id: string };
        shareId = up.id;
      }
    } catch {
      // Conservar en caché de sesión local cuando se trabaja 100 % offline
    }

    this.localShares.set(shareId, rawOpaque);
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://cocinametu.es';
    return {
      share_url: `${origin}/s/${shareId}#${sealed.fragment_key_b64}`,
      fragment_key: `#${sealed.fragment_key_b64}`,
      byte_length: sealed.byte_length,
    };
  }

  async decryptPublicShareRoute(shareId: string, fragmentKey: string): Promise<RecipeCardItem> {
    await this.ensureSeeded();
    let blob = this.localShares.get(shareId);
    if (!blob) {
      const resp = await fetch(`/v1/share/${encodeURIComponent(shareId)}`);
      if (!resp.ok) {
        throw new Error('El enlace compartido no existe o ha caducado en el servidor.');
      }
      blob = new Uint8Array(await resp.arrayBuffer());
    }
    const openedJson = wasm_open_shared_recipe(blob, fragmentKey);
    const bundle = JSON.parse(openedJson) as { recipe: RecipeDocV1 };
    return this.buildCardFromValidatedJson(JSON.stringify(bundle.recipe));
  }

  async savePublicRecipeToWorkspace(card: RecipeCardItem): Promise<void> {
    await this.ensureSeeded();
    const existingIdx = this.recipes.findIndex((r) => r.doc.id === card.doc.id);
    if (existingIdx >= 0) {
      this.recipes[existingIdx] = card;
    } else {
      this.recipes = [card, ...this.recipes];
    }
    await this.persistIfConfigured();
    await this.pushSyncDeltaIfLinked([card.doc]);
  }

  async importDirectSharePayload(
    opaqueBlob: Uint8Array,
    fragmentKey: string,
  ): Promise<RecipeCardItem> {
    await this.ensureSeeded();
    const openedJson = wasm_open_shared_recipe(opaqueBlob, fragmentKey);
    const bundle = JSON.parse(openedJson) as { recipe: RecipeDocV1 };
    const card = this.buildCardFromValidatedJson(JSON.stringify(bundle.recipe));
    await this.savePublicRecipeToWorkspace(card);
    return card;
  }

  async createCollaborativeMailbox(boxId: string): Promise<string> {
    await this.ensureSeeded();
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://cocinametu.es';
    const generated = JSON.parse(wasm_generate_mailbox_invite(origin, boxId.trim())) as {
      box_id: string;
      invite_url: string;
      xwing_pubkey_b64: string;
    };
    this.localMailboxes.set(
      generated.box_id,
      wasm_decode_base64url(generated.xwing_pubkey_b64),
    );
    try {
      await fetch('/v1/mailbox', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          box_id: generated.box_id,
          xwing_pubkey_b64: generated.xwing_pubkey_b64,
        }),
      });
    } catch {
      // Soportar también prueba offline en la misma sesión
    }
    this.lastMailboxUrl = generated.invite_url;
    return generated.invite_url;
  }

  async submitToCollaborativeMailbox(
    inviteUrl: string,
    recipe: RecipeDocV1,
  ): Promise<{ box_id: string; sealed_bytes: number }> {
    await this.ensureSeeded();
    const [beforeHash, fragHash] = inviteUrl.split('#');
    if (!beforeHash || !fragHash) {
      throw new Error('El enlace del buzón debe incluir el hash anti-MITM #blake3_256(pubkey)');
    }
    const parts = beforeHash.split('/').filter(Boolean);
    const boxId = parts[parts.length - 1];
    if (!boxId) {
      throw new Error('Identificador de buzón inválido');
    }

    let pubkeyBytes = this.localMailboxes.get(boxId);
    if (!pubkeyBytes) {
      const resp = await fetch(`/v1/mailbox/${encodeURIComponent(boxId)}/pubkey`);
      if (!resp.ok) {
        throw new Error(`No se pudo obtener la clave pública X-Wing del buzón ${boxId}`);
      }
      pubkeyBytes = new Uint8Array(await resp.arrayBuffer());
    }

    const sealed = wasm_seal_recipe_for_mailbox(
      pubkeyBytes,
      fragHash,
      boxId,
      JSON.stringify(recipe),
    );

    try {
      const copy = new Uint8Array(sealed.byteLength);
      copy.set(sealed);
      await fetch(`/v1/mailbox/${encodeURIComponent(boxId)}/items`, {
        method: 'POST',
        headers: { 'content-type': 'application/octet-stream' },
        body: copy.buffer,
      });
    } catch {
      // Si es buzón local en sesión offline, ya se verificó la encapsulación post-cuántica
    }

    return {
      box_id: boxId,
      sealed_bytes: sealed.byteLength,
    };
  }

  async parseAndSubmitPublicContribution(
    boxId: string,
    pkHashFragment: string,
    rawContributionText: string,
  ): Promise<{ box_id: string; sealed_bytes: number; title: string }> {
    await this.ensureSeeded();
    const docJson = wasm_parse_ocr_recipe(rawContributionText, CATALOG_JSON);
    const doc = JSON.parse(docJson) as RecipeDocV1;
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://cocinametu.es';
    const inviteUrl = `${origin}/m/${boxId}#${pkHashFragment.replace(/^#/, '')}`;
    const res = await this.submitToCollaborativeMailbox(inviteUrl, doc);
    return { ...res, title: doc.title };
  }
}
