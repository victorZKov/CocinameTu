import { invoke } from '@tauri-apps/api/core';
import { createDictation } from './dictation.js';
import type {
  BackupStatusView,
  BindingType,
  BookChapterView,
  BookPreviewState,
  CocinaFileExport,
  CollaborativeMailboxView,
  CompiledBookDownload,
  Dictation,
  ExtractionEngine,
  HybridSearchResponse,
  ImportDecision,
  ImportPreview,
  ImportPreviewOutcome,
  ImportResult,
  ImportSource,
  LinkedBrowserView,
  MailboxPickupPreview,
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
  SpaceInvitePreview,
  SpaceNotice,
  SpaceView,
  SubstitutionGoal,
  SyncPullResult,
  TrimSize,
  VariantSuggestionItem,
  RecipeReview,
  RecipeSuggestion,
  WrittenRecipe,
} from '@recetario/ui-shared';

/** El menú para enviar y la lectura del código con la cámara solo existen en móviles. */
function isMobile(): boolean {
  const agent = navigator.userAgent;
  return (
    /Android|iPhone|iPad/.test(agent) || (agent.includes('Macintosh') && navigator.maxTouchPoints > 1)
  );
}

export class TauriIpcBackend implements RecetarioBackend {
  readonly runtimeKind = 'tauri' as const;
  readonly canImportLinks = true;
  readonly canMakeBook = true;
  readonly dictation: Dictation = createDictation();
  readonly shareText?: (text: string) => Promise<void>;
  readonly shareFile?: (filename: string, mimeType: string, bytesB64: string) => Promise<void>;
  readonly saveExportedFile?: (
    filename: string,
    mimeType: string,
    bytesB64: string,
  ) => Promise<string | null>;
  readonly readQrPhoto?: (width: number, height: number, lumaB64: string) => Promise<string>;
  readonly recognizePhoto?: (jpegBase64: string) => Promise<string>;

  constructor() {
    if (isMobile()) {
      this.shareText = async (text) => {
        await invoke<null>('cmd_share_text', { text });
      };
      this.shareFile = async (filename, mimeType, bytesB64) => {
        await invoke<null>('cmd_share_file', { filename, mimeType, bytesB64 });
      };
      this.readQrPhoto = (width, height, lumaB64) =>
        invoke<string>('cmd_read_qr_photo', { width, height, lumaB64 });
      this.recognizePhoto = (jpegBase64) =>
        invoke<string>('cmd_recognize_photo', { imageBase64: jpegBase64 });
      return;
    }
    this.saveExportedFile = async (filename, _mimeType, bytesB64) =>
      invoke<string | null>('cmd_save_exported_file', {
        fileName: filename,
        bytesB64,
      });
  }

  setup(): Promise<SetupState> {
    return invoke<SetupState>('cmd_setup');
  }

  async finishSetup(): Promise<void> {
    await invoke<null>('cmd_finish_setup');
  }

  async setLock(enabled: boolean): Promise<void> {
    await invoke<null>('cmd_set_lock', { enabled });
  }

  async unlock(): Promise<void> {
    await invoke<null>('cmd_unlock');
  }

  lockNow(): Promise<boolean> {
    return invoke<boolean>('cmd_lock');
  }

  writtenFields(recipeId: string): Promise<WrittenRecipe> {
    return invoke<WrittenRecipe>('cmd_written_fields', { recipeId });
  }

  saveWrittenRecipe(fields: WrittenRecipe, recipeId: string | null): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_save_written_recipe', { fields, recipeId });
  }

  reviewRecipe(fields: WrittenRecipe): Promise<RecipeReview> {
    return invoke<RecipeReview>('cmd_review_recipe', { fields });
  }

  applySuggestions(fields: WrittenRecipe, accepted: RecipeSuggestion[]): Promise<WrittenRecipe> {
    return invoke<WrittenRecipe>('cmd_apply_suggestions', { fields, accepted });
  }

  draftFields(doc: RecipeDocV1): Promise<WrittenRecipe> {
    return invoke<WrittenRecipe>('cmd_draft_fields', { doc });
  }

  rebuildDraft(fields: WrittenRecipe, doc: RecipeDocV1): Promise<RecipeDocV1> {
    return invoke<RecipeDocV1>('cmd_rebuild_draft', { fields, doc });
  }

  updateRecipe(recipe: RecipeDocV1): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_update_recipe', { doc: recipe });
  }

  async deleteRecipe(recipeId: string): Promise<void> {
    await invoke<null>('cmd_delete_recipe', { recipeId });
  }

  setFamilyRating(recipeId: string, rating: number | null): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_set_family_rating', { recipeId, rating });
  }

  markCooked(recipeId: string): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_mark_cooked', { recipeId });
  }

  async listRecipes(): Promise<RecipeCardItem[]> {
    return invoke<RecipeCardItem[]>('cmd_list_recipes');
  }

  async searchHybrid(query: string): Promise<HybridSearchResponse> {
    return invoke<HybridSearchResponse>('cmd_search_hybrid', { query });
  }

  async parseCapture(rawOcrText: string): Promise<ParsedRecipeDraft> {
    return invoke<ParsedRecipeDraft>('cmd_parse_capture', { rawOcrText });
  }

  async parseHtml(urlOrHtml: string): Promise<ParsedRecipeDraft> {
    return invoke<ParsedRecipeDraft>('cmd_parse_html', { rawHtml: urlOrHtml });
  }

  async saveRecipe(
    doc: RecipeDocV1,
    sourceType: SourceType,
    extractionEngine?: ExtractionEngine,
  ): Promise<RecipeCardItem> {
    return invoke<RecipeCardItem>('cmd_save_recipe', {
      doc,
      sourceType,
      extractionEngine: extractionEngine ?? null,
    });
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
    trimSize: TrimSize = 'editorial_170x240',
    paperPpi = 400,
    countryCode: string | null = null,
    postalCode: string | null = null,
  ): Promise<PrintQuoteView> {
    return invoke<PrintQuoteView>('cmd_quote_print_order', {
      pageCount,
      bindingType,
      copies,
      trimSize,
      paperPpi,
      countryCode,
      postalCode,
    });
  }

  async getBackupStatus(): Promise<BackupStatusView> {
    return invoke<BackupStatusView>('cmd_get_backup_status');
  }

  async exportEncryptedBackup(passphrase: string | null): Promise<{
    filename: string;
    bytes_b64: string;
    unique_blobs: number;
  }> {
    // Solo para la fecha del nombre del archivo, que es la del reloj del teléfono.
    return invoke('cmd_export_encrypted_backup', {
      passphrase,
      utcOffsetMinutes: -new Date().getTimezoneOffset(),
    });
  }

  async restoreBackup(bytesB64: string, passphrase: string | null): Promise<BackupStatusView> {
    return invoke<BackupStatusView>('cmd_restore_backup', { bytesB64, passphrase });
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

  async listMailboxes(checkPending: boolean): Promise<CollaborativeMailboxView[]> {
    return invoke<CollaborativeMailboxView[]>('cmd_list_mailboxes', { checkPending });
  }

  async pickupMailbox(boxId: string): Promise<MailboxPickupPreview> {
    return invoke<MailboxPickupPreview>('cmd_pickup_mailbox', { boxId });
  }

  async discardMailboxItems(boxId: string, itemIds: string[]): Promise<number> {
    return invoke<number>('cmd_discard_mailbox_items', { boxId, itemIds });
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

  listSpaces(): Promise<SpaceView[]> {
    return invoke<SpaceView[]>('cmd_list_spaces');
  }

  syncSpaces(): Promise<{ offline: boolean }> {
    return invoke<{ offline: boolean }>('cmd_sync_spaces');
  }

  createSpace(name: string, myName: string): Promise<SpaceView> {
    return invoke<SpaceView>('cmd_create_space', { name, myName });
  }

  async renameSpace(spaceId: string, name: string): Promise<void> {
    await invoke<null>('cmd_rename_space', { spaceId, name });
  }

  async closeSpace(spaceId: string): Promise<void> {
    await invoke<null>('cmd_close_space', { spaceId });
  }

  async leaveSpace(spaceId: string): Promise<void> {
    await invoke<null>('cmd_leave_space', { spaceId });
  }

  async forgetSpace(spaceId: string): Promise<void> {
    await invoke<null>('cmd_forget_space', { spaceId });
  }

  async muteSpace(spaceId: string, muted: boolean): Promise<void> {
    await invoke<null>('cmd_mute_space', { spaceId, muted });
  }

  previewSpaceInvite(text: string): Promise<SpaceInvitePreview> {
    return invoke<SpaceInvitePreview>('cmd_preview_space_invite', { text });
  }

  requestJoinSpace(text: string, myName: string): Promise<SpaceView> {
    return invoke<SpaceView>('cmd_request_join_space', { text, myName });
  }

  async cancelJoinSpace(spaceId: string): Promise<void> {
    await invoke<null>('cmd_cancel_join_space', { spaceId });
  }

  spaceInviteLink(spaceId: string): Promise<string> {
    return invoke<string>('cmd_space_invite_link', { spaceId });
  }

  renewSpaceInvite(spaceId: string): Promise<string> {
    return invoke<string>('cmd_renew_space_invite', { spaceId });
  }

  async admitToSpace(spaceId: string, memberId: string): Promise<void> {
    await invoke<null>('cmd_admit_to_space', { spaceId, memberId });
  }

  async rejectFromSpace(spaceId: string, memberId: string): Promise<void> {
    await invoke<null>('cmd_reject_from_space', { spaceId, memberId });
  }

  async setSpaceAdmin(spaceId: string, memberId: string, admin: boolean): Promise<void> {
    await invoke<null>('cmd_set_space_admin', { spaceId, memberId, admin });
  }

  async removeFromSpace(spaceId: string, memberId: string): Promise<void> {
    await invoke<null>('cmd_remove_from_space', { spaceId, memberId });
  }

  async putRecipeInSpace(recipeId: string, spaceId: string): Promise<void> {
    await invoke<null>('cmd_put_recipe_in_space', { recipeId, spaceId });
  }

  async retireRecipeFromSpace(recipeId: string, spaceId: string): Promise<void> {
    await invoke<null>('cmd_retire_recipe_from_space', { recipeId, spaceId });
  }

  saveSpaceRecipeCopy(recipeId: string): Promise<string> {
    return invoke<string>('cmd_save_space_recipe_copy', { recipeId });
  }

  listNotices(): Promise<SpaceNotice[]> {
    return invoke<SpaceNotice[]>('cmd_list_notices');
  }

  async markNoticesSeen(): Promise<void> {
    await invoke<null>('cmd_mark_notices_seen');
  }

  async resolvePairingCode(relayBaseUrl: string, code: string): Promise<string> {
    return invoke<string>('cmd_resolve_pairing_code', { relayBaseUrl, code });
  }

  async requestWebPairing(qrUri: string): Promise<string | null> {
    return invoke<string | null>('cmd_request_web_pairing', { qrUri });
  }

  async pairWebQrSession(
    relayBaseUrl: string,
    qrUri: string,
    deviceLabel: string,
    screenTicket: string | null,
  ): Promise<LinkedBrowserView> {
    return invoke<LinkedBrowserView>('cmd_pair_web_qr', {
      relayBaseUrl,
      qrUri,
      deviceLabel,
      screenTicket,
    });
  }

  async listLinkedBrowsers(): Promise<LinkedBrowserView[]> {
    return invoke<LinkedBrowserView[]>('cmd_list_linked_browsers');
  }

  async revokeLinkedBrowser(channelId: string): Promise<LinkedBrowserView> {
    return invoke<LinkedBrowserView>('cmd_revoke_linked_browser', { channelId });
  }

  async pendingSyncConflicts(): Promise<ImportPreview[]> {
    return invoke<ImportPreview[]>('cmd_pending_sync_conflicts');
  }

  async pullLinkedBrowsersSync(): Promise<SyncPullResult> {
    return invoke<SyncPullResult>('cmd_pull_linked_browsers_sync');
  }
}
