import { afterPreferences, restoreAfterPreferences, queuePreference } from './preferenceBarrier';
import { invoke } from '@tauri-apps/api/core';
import { bookshelfApi } from './tauri_bookshelf';
import type {
  AppInfo,
  ApplyTypesetScopeInput,
  BackupEntry,
  BeginExportInput,
  BookSummary,
  BrushStrokePoint,
  CreateIssueMarkerInput,
  CreateRegionInput,
  ExportResult,
  FontItem,
  GlossaryTermItem,
  IssueMarkerItem,
  LanguageHint,
  MergeRegionsInput,
  ModelPluginInfo,
  PageItem,
  PdfTextRun,
  PipelineMode,
  PipelineRunSummary,
  PromptTemplateItem,
  ProviderConfig,
  ReadingStateItem,
  RegionItem,
  RestoreBackupResult,
  SaveGlossaryInput,
  SavePromptTemplateInput,
  SaveProviderInput,
  SfxPolicy,
  UpdateIssueMarkerInput,
  UpdateRegionInput,
  VramResidencyStatus,
} from './types';

/** 构造受控 nm:// 二进制图片 URL（Windows WebView2 使用 http://nm.localhost） */
export function nmUrl(route: string): string {
  const cleanRoute = route.startsWith('/') ? route : `/${route}`;
  const isWindows =
    typeof navigator !== 'undefined' && navigator.userAgent.toLowerCase().includes('windows');
  return isWindows ? `http://nm.localhost${cleanRoute}` : `nm://localhost${cleanRoute}`;
}

export function nmPageRawUrl(pageId: string): string { return nmUrl(`/page/${encodeURIComponent(pageId)}/raw`); }
export function nmPageCleanUrl(pageId: string, updatedAt: string): string { return nmUrl(`/page/${encodeURIComponent(pageId)}/clean?v=${encodeURIComponent(updatedAt)}`); }
/** 缩略图 URL 带版本参数（与 `clean?v=` 一致），缩略图缓存被重新生成后 WebView 不会继续用旧副本 */
export function nmPageThumbUrl(pageId: string, updatedAt: string): string { return nmUrl(`/page/${encodeURIComponent(pageId)}/thumb?v=${encodeURIComponent(updatedAt)}`); }
export function nmBookCoverUrl(bookId: string): string { return nmUrl(`/book/${encodeURIComponent(bookId)}/cover`); }
export function nmCustomFontUrl(filename: string): string { return nmUrl(`/font/${encodeURIComponent(filename)}`); }

/** 原生文件对话框的外观参数。路径由 Rust 侧持有，前端只拿到一次性令牌 */
export interface FileDialogSpec {
  title: string;
  defaultFileName: string;
  filterName: string;
  filterExts: string[];
  imageDirectory?: boolean;
  directoryPrefix?: string;
}

export const api = {
  ...bookshelfApi,
  listBooks: () => invoke<BookSummary[]>('list_books'),
  importFolder: (path: string, languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_folder', {
      path,
      languageHint: languageHint ?? null,
      sfxPolicy: sfxPolicy ?? null,
    }),
  importArchive: (path: string, languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_archive', {
      path,
      languageHint: languageHint ?? null,
      sfxPolicy: sfxPolicy ?? null,
    }),
  importPdf: (path: string, languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_pdf', {
      path,
      languageHint: languageHint ?? null,
      sfxPolicy: sfxPolicy ?? null,
    }),
  importImages: (paths: string[], languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_images', {
      paths,
      languageHint: languageHint ?? null,
      sfxPolicy: sfxPolicy ?? null,
    }),
  listBookPages: (bookId: string) => invoke<PageItem[]>('list_book_pages', { bookId }),
  updateBookOptions: (bookId: string, languageHint: LanguageHint, sfxPolicy: SfxPolicy) =>
    invoke<void>('update_book_options', {
      bookId,
      languageHint,
      sfxPolicy,
    }),
  deleteBook: (bookId: string) => invoke<void>('delete_book', { bookId }),
  getReadingState: (bookId: string) =>
    invoke<ReadingStateItem>('get_reading_state', { bookId }),
  saveReadingState: (readingState: ReadingStateItem) =>
    invoke<void>('save_reading_state', { readingState }),
  revealBookSource: (bookId: string, pageId?: string) =>
    invoke<void>('reveal_book_source', { bookId, pageId: pageId ?? null }),

  getAppInfo: () => invoke<AppInfo>('get_app_info'),
  scanModels: () => invoke<ModelPluginInfo[]>('scan_models'),
  listFonts: () => invoke<FontItem[]>('list_fonts'),
  getSettingsMap: () => afterPreferences(() => invoke<Record<string, unknown>>('get_settings_map')),
  setSettingValue: (key: string, value: unknown) =>
    invoke<void>('set_setting_value', { key, value }),
  listPromptTemplates: () => afterPreferences(() => invoke<PromptTemplateItem[]>('list_prompt_templates')),
  listProviders: () => afterPreferences(() => invoke<ProviderConfig[]>('list_providers')),
  saveProvider: (input: SaveProviderInput) => queuePreference(() => invoke<ProviderConfig[]>('save_provider', { input })),
  deleteProvider: (providerId: string) =>
    queuePreference(() => invoke<ProviderConfig[]>('delete_provider', { providerId })),
  deleteProviderSecret: (providerId: string) =>
    queuePreference(() => invoke<void>('delete_provider_secret', { providerId })),
  testProviderConnection: (providerId: string) =>
    invoke<string>('test_provider_connection', { providerId }),
  fetchProviderModels: (providerId: string) =>
    invoke<string[]>('fetch_provider_models', { providerId }),
  createBackup: (includeCleanCache: boolean) =>
    afterPreferences(() => invoke<BackupEntry>('create_backup', { includeCleanCache })),
  listBackups: () => afterPreferences(() => invoke<BackupEntry[]>('list_backups')),
  restoreBackup: (filename: string, trustSources: string | null = null) => restoreAfterPreferences(() => invoke<RestoreBackupResult>('restore_backup', { filename, trustSources })),
  deleteBackup: (filename: string) => invoke<void>('delete_backup', { filename }),
  openAppSubdir: (kind: 'root' | 'models' | 'fonts' | 'backups' | 'logs') =>
    invoke<void>('open_app_subdir', { kind }),
  getRecentErrorLogs: (limit = 50) =>
    invoke<string>('get_recent_error_logs', { limit }),
  clearErrorLogs: () => invoke<void>('clear_error_logs'),

  listPageRegions: (pageId: string) => invoke<RegionItem[]>('list_page_regions', { pageId }),
  runBookPipeline: (
    bookId: string,
    templateId?: string,
    provider?: ProviderConfig,
    mode?: PipelineMode,
    pageIndices?: number[] | null,
  ) =>
    afterPreferences(() => invoke<PipelineRunSummary>('run_book_pipeline', {
      bookId,
      templateId: templateId ?? null,
      providerId: provider?.provider_id ?? null, expected: provider ?? null,
      mode: mode ?? null,
      pageIndices: pageIndices ?? null,
    })),
  runPagePipeline: (
    bookId: string,
    pageId: string,
    templateId?: string,
    provider?: ProviderConfig,
    onlyBranch?: PipelineMode,
  ) =>
    afterPreferences(() => invoke<PipelineRunSummary>('run_page_pipeline', {
      bookId,
      pageId,
      onlyBranch: onlyBranch ?? null,
      templateId: templateId ?? null,
      providerId: provider?.provider_id ?? null, expected: provider ?? null,
    })),
  retryFailedPages: (bookId: string, templateId?: string, provider?: ProviderConfig) =>
    afterPreferences(() => invoke<PipelineRunSummary>('retry_failed_pages', {
      bookId,
      templateId: templateId ?? null,
      providerId: provider?.provider_id ?? null, expected: provider ?? null,
    })),
  cancelPipeline: () => invoke<void>('cancel_pipeline'),
  reInpaintRegion: (regionId: string, engine?: 'lama' | 'http_plugin') =>
    invoke<void>('re_inpaint_region', { regionId, engine: engine ?? null }),
  ocrSingleRegion: (regionId: string) =>
    invoke<RegionItem>('ocr_single_region', { regionId }),
  retranslateRegion: (regionId: string, templateId?: string, provider?: ProviderConfig) =>
    afterPreferences(() => invoke<string>('retranslate_region', {
      regionId,
      templateId: templateId ?? null,
      providerId: provider?.provider_id ?? null, expected: provider ?? null,
    })),
  getVramStatus: () => invoke<VramResidencyStatus>('get_vram_status'),
  applyTypesetSettings: (input: ApplyTypesetScopeInput) =>
    invoke<number>('apply_typeset_settings', { input }),
  /** 只读预估一次重排版会改写的页数与气泡数，供整卷确认框显示 */
  countTypesetTargets: (input: ApplyTypesetScopeInput) =>
    invoke<{ pages: number; regions: number }>('count_typeset_targets', { input }),
  releaseVram: (providerId?: string) =>
    invoke<string>('release_vram', { providerId: providerId ?? null }),
  restoreCleanBrush: (pageId: string, strokes: BrushStrokePoint[], radiusNorm: number) =>
    invoke<PageItem>('restore_clean_brush', { pageId, strokes, radiusNorm }),
  inpaintCleanBrush: (pageId: string, strokes: BrushStrokePoint[], radiusNorm: number) =>
    invoke<PageItem>('inpaint_clean_brush', { pageId, strokes, radiusNorm }),
  listGlossaryTerms: (bookId?: string) =>
    invoke<GlossaryTermItem[]>('list_glossary_terms', { bookId: bookId ?? null }),
  upsertGlossaryTerm: (input: SaveGlossaryInput) =>
    invoke<GlossaryTermItem>('upsert_glossary_term', { input }),
  deleteGlossaryTerm: (id: string) => invoke<void>('delete_glossary_term', { id }),
  cancelGlossary: () => invoke<void>('cancel_glossary'),
  extractBookGlossary: (bookId: string, providerId?: string) =>
    invoke<GlossaryTermItem[]>('extract_book_glossary', {
      bookId,
      providerId: providerId ?? null,
    }),
  confirmBookGlossary: (bookId: string) => invoke<number>('confirm_book_glossary', { bookId }),
  discardBookGlossary: (bookId: string) => invoke<number>('discard_book_glossary', { bookId }),
  upsertPromptTemplate: (input: SavePromptTemplateInput) =>
    invoke<PromptTemplateItem>('upsert_prompt_template', { input }),
  deletePromptTemplate: (id: string) => invoke<void>('delete_prompt_template', { id }),

  createRegion: (input: CreateRegionInput) => invoke<RegionItem>('create_region', { input }),
  updateRegion: (input: UpdateRegionInput) => invoke<RegionItem>('update_region', { input }),
  deleteRegions: (pageId: string, regionIds: string[]) =>
    invoke<RegionItem[]>('delete_regions', { pageId, regionIds }),
  mergeRegions: (input: MergeRegionsInput) => invoke<RegionItem[]>('merge_regions', { input }),
  syncPageRegionsSnapshot: (
    pageId: string,
    expectedPageUpdatedAt: string,
    regions: RegionItem[],
    expectedRegions: RegionItem[],
    issueLinks: { id: string; region_id: string | null }[],
    expectedIssueLinks: { id: string; region_id: string | null }[],
  ) =>
    invoke<RegionItem[]>('sync_page_regions_snapshot', {
      pageId,
      expectedPageUpdatedAt,
      regions, expectedRegions, issueLinks, expectedIssueLinks,
    }),
  setPageLocked: (pageId: string, locked: boolean) =>
    invoke<PageItem>('set_page_locked', { pageId, locked }),
  listIssueMarkers: (bookId: string, pageId?: string, stateFilter?: string) =>
    invoke<IssueMarkerItem[]>('list_issue_markers', {
      bookId,
      pageId: pageId ?? null,
      stateFilter: stateFilter ?? null,
    }),
  createIssueMarker: (input: CreateIssueMarkerInput) =>
    invoke<IssueMarkerItem>('create_issue_marker', { input }),
  updateIssueMarker: (input: UpdateIssueMarkerInput) =>
    invoke<IssueMarkerItem>('update_issue_marker', { input }),
  deleteIssueMarker: (id: string) => invoke<void>('delete_issue_marker', { id }),

  beginExportSession: (input: BeginExportInput, targetToken: string) =>
    invoke<string>('begin_export_session', { input, targetToken }),
  listPagesRegionsBatch: (pageIds: string[]) =>
    invoke<Record<string, RegionItem[]>>('list_pages_regions_batch', { pageIds }),
  setExportPageText: (
    sessionId: string, pageIndex: number, pageId: string,
    runs: PdfTextRun[],
  ) => invoke<void>('set_export_page_text', { sessionId, pageIndex, pageId, runs }),
  previewUpscaler: () => afterPreferences(() => invoke<{ id: string; origin: string | null; fingerprint: string }>('preview_upscaler')),
  appendExportPage: (
    sessionId: string, pageIndex: number, pageId: string,
    width: number,
    height: number,
    bytes: Uint8Array, route?: string, pixelFormat?: 'encoded' | 'rgba8',
  ) =>
    invoke<void>('append_export_page', bytes, {
      headers: {
        'x-export-session': sessionId,
        ...(route ? { 'x-upscale-route': route } : {}),
        ...(pixelFormat === 'rgba8' ? { 'x-pixel-format': 'rgba8' } : {}),
        'x-page-index': String(pageIndex),
        'x-page-id': pageId,
        'x-width': String(width),
        'x-height': String(height),
      },
    }),
  finalizeExportSession: (sessionId: string) =>
    invoke<ExportResult>('finalize_export_session', { sessionId }),
  cancelExportSession: (sessionId: string) =>
    invoke<void>('cancel_export_session', { sessionId }),
  saveHttpPluginSecret: (modelId: string, apiKey: string, task: string, expectedEndpoint: string, authorizeWithoutKey: boolean) =>
    invoke<void>('save_http_plugin_secret', { modelId, apiKey, task, expectedEndpoint, authorizeWithoutKey }),
  deleteHttpPluginSecret: (modelId: string, task?: string) =>
    invoke<void>('delete_http_plugin_secret', { modelId, task: task ?? null }),
  /** Rust 侧弹出保存对话框。选定的路径只登记在后端，这里拿回一次性令牌与文件名；取消返回 null */
  pickExportTarget: (spec: FileDialogSpec) =>
    invoke<{ token: string; fileName: string } | null>('pick_export_target', { spec }),
  writeExportedFileBytes: (token: string, bytes: Uint8Array) =>
    invoke<number>('write_exported_file_bytes', bytes, {
      headers: {
        'x-export-token': token,
      },
    }),
  writeExportedTextFile: (token: string, content: string) =>
    invoke<number>('write_exported_text_file', { token, content }),
  /** Rust 侧弹出打开对话框并读入校对文本；路径不经过前端。取消返回 null */
  pickImportTextFile: (spec: FileDialogSpec) =>
    invoke<{ fileName: string; content: string } | null>('pick_import_text_file', { spec }),
};
