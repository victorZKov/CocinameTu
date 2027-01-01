import type {
  BackupStatusView,
  BindingType,
  BookPreviewState,
  BookTemplateStyle,
  CocinaFileExport,
  CompiledBookDownload,
  Difficulty,
  DishCategory,
  HybridSearchResponse,
  ImportChoice,
  ImportConflictView,
  ImportDecision,
  ImportPreview,
  ImportPreviewOutcome,
  ImportResult,
  ImportSource,
  LinkedBrowserView,
  NutritionPerServingView,
  OfflineQrView,
  PrintQuoteView,
  RecipeCardItem,
  RecipeDocV1,
  ScaledRecipe,
  ScalingMode,
  ShareLinkRequest,
  ShareLinkView,
  ShareRequest,
  SubstitutionGoal,
  TrimSize,
  UnlockWay,
  VariantSuggestionItem,
  WrittenRecipe,
} from './types.js';

import trimSizeJson from '../../../contract-fixtures/trim-size.json';
import bindingTypeJson from '../../../contract-fixtures/binding-type.json';
import bookTemplateStyleJson from '../../../contract-fixtures/book-template-style.json';
import difficultyJson from '../../../contract-fixtures/difficulty.json';
import dishCategoryJson from '../../../contract-fixtures/dish-category.json';
import scalingModeJson from '../../../contract-fixtures/scaling-mode.json';
import substitutionGoalJson from '../../../contract-fixtures/substitution-goal.json';
import importChoiceJson from '../../../contract-fixtures/import-choice.json';
import unlockWayJson from '../../../contract-fixtures/unlock-way.json';
import writtenRecipeJson from '../../../contract-fixtures/written-recipe.json';
import recipeDocV1Json from '../../../contract-fixtures/recipe-doc-v1.json';
import recipeCardItemJson from '../../../contract-fixtures/recipe-card-item.json';
import scaledRecipeJson from '../../../contract-fixtures/scaled-recipe.json';
import nutritionPerServingJson from '../../../contract-fixtures/nutrition-per-serving.json';
import variantSuggestionJson from '../../../contract-fixtures/variant-suggestion.json';
import hybridSearchResponseJson from '../../../contract-fixtures/hybrid-search-response.json';
import bookSpecInputJson from '../../../contract-fixtures/book-spec-input.json';
import bookPreviewStateJson from '../../../contract-fixtures/book-preview-state.json';
import compiledBookDownloadJson from '../../../contract-fixtures/compiled-book-download.json';
import printQuoteJson from '../../../contract-fixtures/print-quote.json';
import backupStatusJson from '../../../contract-fixtures/backup-status.json';
import linkedBrowserJson from '../../../contract-fixtures/linked-browser.json';
import shareLinkRequestJson from '../../../contract-fixtures/share-link-request.json';
import shareLinkJson from '../../../contract-fixtures/share-link.json';
import cocinaFileExportJson from '../../../contract-fixtures/cocina-file-export.json';
import offlineQrJson from '../../../contract-fixtures/offline-qr.json';
import importSourceJson from '../../../contract-fixtures/import-source.json';
import importConflictJson from '../../../contract-fixtures/import-conflict.json';
import importPreviewJson from '../../../contract-fixtures/import-preview.json';
import importPreviewOutcomeJson from '../../../contract-fixtures/import-preview-outcome.json';
import importDecisionJson from '../../../contract-fixtures/import-decision.json';
import importResultJson from '../../../contract-fixtures/import-result.json';

/**
 * TypeScript widens JSON string literals to `string` when importing `.json` modules.
 * This helper keeps all object keys, nested shapes, arrays, numbers, booleans, and nullability
 * strictly checked via `satisfies`, while the exhaustive `EXPECTED_*` maps and Vitest assertions
 * verify every string-literal union member.
 */
type WidenStringUnions<T> = T extends string
  ? string
  : T extends Array<infer U>
    ? Array<WidenStringUnions<U>>
    : T extends object
      ? { [K in keyof T]: WidenStringUnions<T[K]> }
      : T;

export const EXPECTED_TRIM_SIZES = {
  editorial_170x240: true,
  compact_a5: true,
  square_210x210: true,
} as const satisfies Record<TrimSize, true>;

export const EXPECTED_BINDING_TYPES = {
  hardcover: true,
  paperback: true,
  coil: true,
} as const satisfies Record<BindingType, true>;

export const EXPECTED_BOOK_TEMPLATE_STYLES = {
  classic_family: true,
  modern_bento: true,
  kitchen_coil: true,
} as const satisfies Record<BookTemplateStyle, true>;

export const EXPECTED_DIFFICULTIES = {
  easy: true,
  medium: true,
  hard: true,
} as const satisfies Record<Difficulty, true>;

export const EXPECTED_DISH_CATEGORIES = {
  starter: true,
  main: true,
  soup: true,
  dessert: true,
  sauce: true,
  drink: true,
} as const satisfies Record<DishCategory, true>;

export const EXPECTED_SCALING_MODES = {
  linear: true,
  sublinear_spice: true,
  leavening: true,
  fixed_frying: true,
} as const satisfies Record<ScalingMode, true>;

export const EXPECTED_SUBSTITUTION_GOALS = {
  lower_fat: true,
  gluten_free: true,
  vegan: true,
  boost_umami: true,
  reduce_sugar: true,
} as const satisfies Record<SubstitutionGoal, true>;

export const EXPECTED_IMPORT_CHOICES = {
  save: true,
  save_as_family_variant: true,
  update_existing: true,
  skip: true,
} as const satisfies Record<ImportChoice, true>;

export const EXPECTED_UNLOCK_WAYS = {
  face: true,
  finger: true,
  finger_or_face: true,
  code: true,
} as const satisfies Record<UnlockWay, true>;

export const enumFixtures = {
  trimSize: trimSizeJson satisfies string[],
  bindingType: bindingTypeJson satisfies string[],
  bookTemplateStyle: bookTemplateStyleJson satisfies string[],
  difficulty: difficultyJson satisfies string[],
  dishCategory: dishCategoryJson satisfies string[],
  scalingMode: scalingModeJson satisfies string[],
  substitutionGoal: substitutionGoalJson satisfies string[],
  importChoice: importChoiceJson satisfies string[],
  unlockWay: unlockWayJson satisfies string[],
};

type BookSpecInput = Pick<
  BookPreviewState,
  'title' | 'subtitle' | 'dedication' | 'binding_type' | 'trim_size' | 'paper_ppi' | 'template_style'
>;

export const dtoFixtures = {
  writtenRecipe: writtenRecipeJson satisfies WrittenRecipe,
  recipeDocV1: recipeDocV1Json satisfies WidenStringUnions<RecipeDocV1>,
  recipeCardItem: recipeCardItemJson satisfies WidenStringUnions<RecipeCardItem>,
  scaledRecipe: scaledRecipeJson satisfies WidenStringUnions<ScaledRecipe>,
  nutritionPerServing: nutritionPerServingJson satisfies NutritionPerServingView,
  variantSuggestion: variantSuggestionJson satisfies WidenStringUnions<VariantSuggestionItem>,
  hybridSearchResponse: hybridSearchResponseJson satisfies WidenStringUnions<HybridSearchResponse>,
  bookSpecInput: bookSpecInputJson satisfies WidenStringUnions<BookSpecInput>,
  bookPreviewState: bookPreviewStateJson satisfies WidenStringUnions<BookPreviewState>,
  compiledBookDownload: compiledBookDownloadJson satisfies CompiledBookDownload,
  printQuote: printQuoteJson satisfies PrintQuoteView,
  backupStatus: backupStatusJson satisfies BackupStatusView,
  linkedBrowser: linkedBrowserJson satisfies LinkedBrowserView,
  shareRequest: shareLinkRequestJson satisfies ShareRequest,
  shareLinkRequest: shareLinkRequestJson satisfies ShareLinkRequest,
  shareLink: shareLinkJson satisfies ShareLinkView,
  cocinaFileExport: cocinaFileExportJson satisfies CocinaFileExport,
  offlineQr: offlineQrJson satisfies OfflineQrView,
  importSource: importSourceJson satisfies Array<WidenStringUnions<ImportSource>>,
  importConflict: importConflictJson satisfies Array<WidenStringUnions<ImportConflictView>>,
  importPreview: importPreviewJson satisfies WidenStringUnions<ImportPreview>,
  importPreviewOutcome: importPreviewOutcomeJson satisfies Array<
    WidenStringUnions<ImportPreviewOutcome>
  >,
  importDecision: importDecisionJson satisfies WidenStringUnions<ImportDecision>,
  importResult: importResultJson satisfies WidenStringUnions<ImportResult>,
};
