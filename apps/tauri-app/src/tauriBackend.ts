import { invoke } from '@tauri-apps/api/core';
import type {
  BackupStatusView,
  BindingType,
  BookChapterView,
  BookPreviewState,
  CocinaFileExport,
  CompiledBookDownload,
  HybridSearchResponse,
  ImportDecision,
  ImportPreviewOutcome,
  ImportResult,
  ImportSource,
  LinkedBrowserView,
  NutritionPerServingView,
  OfflineQrView,
  PrintQuoteView,
  RecetarioBackend,
  RecipeCardItem,
  RecipeDocV1,
  ScaledRecipe,
  ShareLinkRequest,
  ShareLinkView,
  ShareRequest,
  SubstitutionGoal,
  VariantSuggestionItem,
} from '@recetario/ui-shared';

export class TauriIpcBackend implements RecetarioBackend {
  readonly runtimeKind = 'tauri' as const;

  async listRecipes(): Promise<RecipeCardItem[]> {
    return invoke<RecipeCardItem[]>('cmd_list_recipes');
  }

  async searchHybrid(query: string): Promise<HybridSearchResponse> {
    return invoke<HybridSearchResponse>('cmd_search_hybrid', { query });
  }

  recognizePhoto(jpegBase64: string): Promise<string> {
    return invoke<string>('cmd_recognize_photo', { imageBase64: jpegBase64 });
  }

  async captureFromOcrText(rawOcrText: string): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_capture_ocr', { rawOcrText });
  }

  async importFromHtmlOrUrl(urlOrHtml: string): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_import_html', { rawHtml: urlOrHtml });
  }

  async scaleRecipe(recipe: RecipeDocV1, targetServings: number): Promise<ScaledRecipe> {
    return invoke<ScaledRecipe>('cmd_scale_recipe', {
      recipe,
      targetServings: Math.max(1, Math.min(100, Math.round(targetServings))),
    });
  }

  async analyzeNutrition(recipe: RecipeDocV1): Promise<NutritionPerServingView> {
    return invoke<NutritionPerServingView>('cmd_analyze_nutrition', { recipe });
  }

  async suggestVariants(
    recipe: RecipeDocV1,
    goal: SubstitutionGoal,
  ): Promise<VariantSuggestionItem[]> {
    return invoke<VariantSuggestionItem[]>('cmd_suggest_variants', { recipe, goal });
  }

  async saveVariantAsNewRecipe(
    baseRecipe: RecipeDocV1,
    goal: SubstitutionGoal,
    suggestions: VariantSuggestionItem[],
  ): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_save_variant_recipe', {
      baseRecipe,
      goal,
      suggestions,
    });
  }

  async attachPhotoDataUrl(recipeId: string, dataUrl: string): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_attach_photo', { recipeId, dataUrl });
  }

  async setCookingWakeLock(enabled: boolean): Promise<boolean> {
    return invoke<boolean>('cmd_set_cooking_wake_lock', { enabled });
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
    return invoke<BookPreviewState>('cmd_preview_book_studio', {
      spec,
      chaptersOverride: chaptersOverride ?? null,
    });
  }

  async compileBookPdfs(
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
  ): Promise<CompiledBookDownload> {
    return invoke<CompiledBookDownload>('cmd_compile_book_pdfs', {
      spec,
      chaptersOverride: chaptersOverride ?? null,
    });
  }

  async quotePrintOrder(
    pageCount: number,
    bindingType: BindingType,
    copies: number,
  ): Promise<PrintQuoteView> {
    return invoke<PrintQuoteView>('cmd_quote_print_order', {
      pageCount,
      bindingType,
      copies,
    });
  }

  async getBackupStatus(): Promise<BackupStatusView> {
    return invoke<BackupStatusView>('cmd_get_backup_status');
  }

  async exportEncryptedBackup(
    passphrase: string | null,
  ): Promise<{ filename: string; bytes_b64: string; unique_blobs: number }> {
    return invoke<{ filename: string; bytes_b64: string; unique_blobs: number }>(
      'cmd_export_encrypted_backup',
      { passphrase },
    );
  }

  async createShareLink(request: ShareLinkRequest): Promise<ShareLinkView> {
    return invoke<ShareLinkView>('cmd_create_share_link', { request });
  }

  async listShareLinks(recipeId?: string | null): Promise<ShareLinkView[]> {
    return invoke<ShareLinkView[]>('cmd_list_share_links', { recipeId: recipeId ?? null });
  }

  async revokeShareLink(shareId: string): Promise<void> {
    await invoke<null>('cmd_revoke_share_link', { shareId });
  }

  async exportCocinaFile(
    request: ShareRequest,
    passphrase: string | null,
  ): Promise<CocinaFileExport> {
    return invoke<CocinaFileExport>('cmd_export_cocina_file', { request, passphrase });
  }

  async encodeOfflineQr(recipeId: string, sharedBy: string | null): Promise<OfflineQrView> {
    return invoke<OfflineQrView>('cmd_encode_offline_qr', { recipeId, sharedBy });
  }

  async previewImport(source: ImportSource): Promise<ImportPreviewOutcome> {
    return invoke<ImportPreviewOutcome>('cmd_preview_import', { source });
  }

  async applyImport(importToken: string, decisions: ImportDecision[]): Promise<ImportResult> {
    return invoke<ImportResult>('cmd_apply_import', { importToken, decisions });
  }

  async createCollaborativeMailbox(boxId: string): Promise<string> {
    return invoke<string>('cmd_create_mailbox', { boxId });
  }

  async submitToCollaborativeMailbox(
    inviteUrl: string,
    recipe: RecipeDocV1,
  ): Promise<{ box_id: string; sealed_bytes: number }> {
    const [box_id, sealed_bytes] = await invoke<[string, number]>('cmd_submit_to_mailbox', {
      inviteUrl,
      recipe,
    });
    return { box_id, sealed_bytes };
  }

  async pairWebQrSession(
    relayBaseUrl: string,
    qrUri: string,
    deviceLabel: string,
  ): Promise<LinkedBrowserView> {
    return invoke<LinkedBrowserView>('cmd_pair_web_qr', {
      relayBaseUrl,
      qrUri,
      deviceLabel,
    });
  }

  async listLinkedBrowsers(): Promise<LinkedBrowserView[]> {
    return invoke<LinkedBrowserView[]>('cmd_list_linked_browsers');
  }

  async revokeLinkedBrowser(channelId: string): Promise<LinkedBrowserView> {
    return invoke<LinkedBrowserView>('cmd_revoke_linked_browser', { channelId });
  }
}
