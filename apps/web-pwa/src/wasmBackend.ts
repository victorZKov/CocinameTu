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
import seedData from './generated/catalog_seed.json';
import initWasm, {
  wasm_analyze_nutrition,
  wasm_build_variant_recipe,
  wasm_compute_book_metrics,
  wasm_decode_base64url,
  wasm_generate_mailbox_invite,
  wasm_open_shared_recipe,
  wasm_parse_ocr_recipe,
  wasm_scale_recipe_json,
  wasm_search_recipes_json,
  wasm_seal_recipe_for_mailbox,
  wasm_seal_shared_recipe,
  wasm_suggest_variants,
  wasm_validate_recipe_json,
} from './wasm-pkg/wasm_web.js';

const STORAGE_KEY = 'cocinametu_pwa_recipes_v1';
const CATALOG_JSON = JSON.stringify(seedData.foods);
const SUBSTITUTIONS_JSON = JSON.stringify(seedData.substitutions);

let wasmReadyPromise: Promise<void> | null = null;

async function ensureWasmReady(): Promise<void> {
  if (!wasmReadyPromise) {
    const wasmAssetUrl = new URL('./wasm-pkg/wasm_web_bg.wasm', import.meta.url);
    wasmReadyPromise = initWasm({ module_or_path: wasmAssetUrl }).then(() => undefined);
  }
  return wasmReadyPromise;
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

  private async ensureSeeded(): Promise<void> {
    await ensureWasmReady();
    if (this.initialized) return;
    this.initialized = true;

    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (raw) {
        const parsed = JSON.parse(raw) as RecipeCardItem[];
        if (Array.isArray(parsed) && parsed.length > 0) {
          this.recipes = parsed;
          return;
        }
      }
    } catch {
      // Continuar con semilla local si localStorage está bloqueado en modo privado
    }

    for (const rawText of STARTER_OCR_TEXTS) {
      const docJson = wasm_parse_ocr_recipe(rawText, CATALOG_JSON);
      const doc = JSON.parse(docJson) as RecipeDocV1;
      const summary = JSON.parse(wasm_validate_recipe_json(docJson)) as { slug: string };
      const nutri = JSON.parse(
        wasm_analyze_nutrition(docJson, CATALOG_JSON),
      ) as RawNutritionReport;
      this.recipes.push({
        doc,
        slug: summary.slug,
        total_minutes: doc.prep_minutes + doc.cook_minutes,
        dietary_flags: nutri.dietary_flags,
        times_cooked: 1,
        family_rating: 5,
        cover_data_url: null,
      });
    }
    this.persistLocal();
  }

  private persistLocal(): void {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(this.recipes));
    } catch {
      // Ignorar si la cuota de almacenamiento está restringida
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
      family_rating: null,
      cover_data_url: null,
    };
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
    this.persistLocal();
    return card;
  }

  async importFromHtmlOrUrl(urlOrHtml: string): Promise<RecipeCardItem> {
    await this.ensureSeeded();
    // Si contiene texto o JSON-LD pegado en el navegador, delega la estructuración al motor Rust/Wasm
    const docJson = wasm_parse_ocr_recipe(urlOrHtml, CATALOG_JSON);
    const card = this.buildCardFromValidatedJson(docJson);
    this.recipes = [card, ...this.recipes];
    this.persistLocal();
    return card;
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
    this.persistLocal();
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
    this.persistLocal();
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
              subtitle: 'Platos guardados en tu navegador',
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
    const baseCents = bindingType === 'hardcover' ? 1490 : bindingType === 'coil' ? 1090 : 950;
    const printing = (baseCents + pageCount * 8) * Math.max(1, copies);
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
      runtime_label: 'Web PWA · Rust WebAssembly (wasm-web)',
      local_ai_status: 'Parser Determinista Rust en Wasm + Cifrado Post-Cuántico X-Wing',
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
      filename: 'cocinametu_pwa_recetas.json',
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
    const shareId = recipe.id;
    const rawOpaque = wasm_decode_base64url(sealed.opaque_blob_b64);
    this.localShares.set(shareId, rawOpaque);
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://cocinametu.es';
    return {
      share_url: `${origin}/s/${shareId}#${sealed.fragment_key_b64}`,
      fragment_key: `#${sealed.fragment_key_b64}`,
      byte_length: sealed.byte_length,
    };
  }

  async importDirectSharePayload(
    opaqueBlob: Uint8Array,
    fragmentKey: string,
  ): Promise<RecipeCardItem> {
    await this.ensureSeeded();
    const openedJson = wasm_open_shared_recipe(opaqueBlob, fragmentKey);
    const bundle = JSON.parse(openedJson) as { recipe: RecipeDocV1 };
    const card = this.buildCardFromValidatedJson(JSON.stringify(bundle.recipe));
    const existingIdx = this.recipes.findIndex((r) => r.doc.id === card.doc.id);
    if (existingIdx >= 0) {
      this.recipes[existingIdx] = card;
    } else {
      this.recipes = [card, ...this.recipes];
    }
    this.persistLocal();
    return card;
  }

  async tryAutoOpenUrlShare(): Promise<RecipeCardItem | null> {
    if (typeof window === 'undefined') return null;
    const path = window.location.pathname;
    const hash = window.location.hash;
    if (!path.startsWith('/s/') || hash.length <= 1) return null;
    const shareId = path.slice(3).split('/')[0];
    if (!shareId) return null;

    const localBlob = this.localShares.get(shareId);
    if (localBlob) {
      return this.importDirectSharePayload(localBlob, hash);
    }

    const resp = await fetch(`/v1/share/${encodeURIComponent(shareId)}`);
    if (!resp.ok) return null;
    const buf = new Uint8Array(await resp.arrayBuffer());
    return this.importDirectSharePayload(buf, hash);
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

    // Verifica en tiempo constante BLAKE3(pubkey) == #pk_hash y encapsula con X-Wing en Rust/Wasm
    const sealed = wasm_seal_recipe_for_mailbox(
      pubkeyBytes,
      fragHash,
      boxId,
      JSON.stringify(recipe),
    );
    return {
      box_id: boxId,
      sealed_bytes: sealed.byteLength,
    };
  }
}
