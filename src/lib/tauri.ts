import { invoke } from '@tauri-apps/api/core';
import type {
  AppInfo,
  BackupEntry,
  BookSummary,
  FontItem,
  LanguageHint,
  ModelPluginInfo,
  PageItem,
  PromptTemplateItem,
  ProviderConfig,
  ReadingStateItem,
  SaveProviderInput,
  SfxPolicy,
} from './types';

/** 构造受控 nm:// 二进制图片 URL（Windows WebView2 使用 http://nm.localhost） */
export function nmUrl(route: string): string {
  const cleanRoute = route.startsWith('/') ? route : `/${route}`;
  const isWindows =
    typeof navigator !== 'undefined' && navigator.userAgent.toLowerCase().includes('windows');
  return isWindows ? `http://nm.localhost${cleanRoute}` : `nm://localhost${cleanRoute}`;
}

export function nmPageRawUrl(pageId: string): string {
  return nmUrl(`/page/${encodeURIComponent(pageId)}/raw`);
}

export function nmPageCleanUrl(pageId: string, updatedAt: string): string {
  return nmUrl(`/page/${encodeURIComponent(pageId)}/clean?v=${encodeURIComponent(updatedAt)}`);
}

export function nmBookCoverUrl(bookId: string): string {
  return nmUrl(`/book/${encodeURIComponent(bookId)}/cover`);
}

export const api = {
  listBooks: () => invoke<BookSummary[]>('list_books'),
  importFolder: (path: string, languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_folder', {
      path,
      language_hint: languageHint ?? null,
      sfx_policy: sfxPolicy ?? null,
    }),
  importArchive: (path: string, languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_archive', {
      path,
      language_hint: languageHint ?? null,
      sfx_policy: sfxPolicy ?? null,
    }),
  importPdf: (path: string, languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_pdf', {
      path,
      language_hint: languageHint ?? null,
      sfx_policy: sfxPolicy ?? null,
    }),
  importImages: (paths: string[], languageHint?: LanguageHint, sfxPolicy?: SfxPolicy) =>
    invoke<BookSummary>('import_book_images', {
      paths,
      language_hint: languageHint ?? null,
      sfx_policy: sfxPolicy ?? null,
    }),
  listBookPages: (bookId: string) => invoke<PageItem[]>('list_book_pages', { book_id: bookId }),
  updateBookOptions: (bookId: string, languageHint: LanguageHint, sfxPolicy: SfxPolicy) =>
    invoke<void>('update_book_options', {
      book_id: bookId,
      language_hint: languageHint,
      sfx_policy: sfxPolicy,
    }),
  deleteBook: (bookId: string) => invoke<void>('delete_book', { book_id: bookId }),
  getReadingState: (bookId: string) =>
    invoke<ReadingStateItem>('get_reading_state', { book_id: bookId }),
  saveReadingState: (readingState: ReadingStateItem) =>
    invoke<void>('save_reading_state', { reading_state: readingState }),
  revealBookSource: (bookId: string, pageId?: string) =>
    invoke<void>('reveal_book_source', { book_id: bookId, page_id: pageId ?? null }),

  getAppInfo: () => invoke<AppInfo>('get_app_info'),
  scanModels: () => invoke<ModelPluginInfo[]>('scan_models'),
  listFonts: () => invoke<FontItem[]>('list_fonts'),
  getSettingsMap: () => invoke<Record<string, unknown>>('get_settings_map'),
  setSettingValue: (key: string, value: unknown) =>
    invoke<void>('set_setting_value', { key, value }),
  listPromptTemplates: () => invoke<PromptTemplateItem[]>('list_prompt_templates'),
  listProviders: () => invoke<ProviderConfig[]>('list_providers'),
  saveProvider: (input: SaveProviderInput) => invoke<ProviderConfig[]>('save_provider', { input }),
  deleteProviderSecret: (providerId: string) =>
    invoke<void>('delete_provider_secret', { provider_id: providerId }),
  createBackup: (includeCleanCache: boolean) =>
    invoke<BackupEntry>('create_backup', { include_clean_cache: includeCleanCache }),
  listBackups: () => invoke<BackupEntry[]>('list_backups'),
  restoreBackup: (filename: string) => invoke<void>('restore_backup', { filename }),
  openAppSubdir: (kind: 'root' | 'models' | 'fonts' | 'backups') =>
    invoke<void>('open_app_subdir', { kind }),
};
