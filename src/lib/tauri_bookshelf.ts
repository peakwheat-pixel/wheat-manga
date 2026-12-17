import { invoke } from '@tauri-apps/api/core';
import { relocateApi } from './tauri_relocate';
import type { BookSummary, ChapterSummary, LanguageHint, SfxPolicy, TagItem } from './types';

export type {
  BookSourceHealth,
  PrefixMigrateBookPreview,
  RelocateApplyResult,
  RelocatePlanItem,
  RelocatePreview,
} from './tauri_relocate';

export interface ArchivePageMove {
  page_id: string;
  original_name: string;
  sort_name: string;
  from: number;
  to: number;
  is_trashed: boolean;
}

export interface ArchiveOrderSection {
  chapter_id: string | null;
  title: string;
  status: 'unchanged' | 'suggested' | 'review' | 'blocked';
  message: string | null;
  choices: { token: string; label: string; moves: ArchivePageMove[] }[];
}

export type ChapterKind = 'chapter' | 'volume' | 'extra';

export interface BatchChapterCandidate {
  source_type: string;
  source_path: string;
  display_rel: string;
  page_count: number;
  kind: ChapterKind;
  volume: number | null;
  main_num: number | null;
  sub_num: number | null;
  subtitle: string | null;
  suggested_title: string;
  logical_key: string | null;
  status: 'new' | 'exists_path' | 'duplicate_logical';
  matched_chapter_title: string | null;
  selected: boolean;
}

export interface BatchChapterImportResult {
  imported_count: number;
  imported_pages: number;
  skipped_existing: number;
  failures: string[];
}

export interface OrganizeChapterPreview {
  chapter_id: string;
  current_title: string;
  suggested_title: string;
  source_path: string;
  page_count: number;
  kind: ChapterKind;
  volume: number | null;
  main_num: number | null;
  sub_num: number | null;
  subtitle: string | null;
  from_order: number;
  to_order: number;
}

export interface BatchDeleteBooksResult {
  removed_book_ids: string[];
  failures: { book_id: string; error: string }[];
}

export interface WebtoonSplitOptions {
  merge_first: boolean;
  target_height: number;
  min_height: number;
  max_height: number;
  hard_max_height: number;
  output_format: 'auto' | 'png';
}

export interface WebtoonSplitReport {
  output_dir: string;
  input_image_count: number;
  output_image_count: number;
  passthrough_count: number;
  solid_seam_cuts: number;
  low_grad_cuts: number;
  fallback_cuts: number;
  chapter_dirs: number;
}

export interface WebtoonSplitImportInput {
  source_type: 'folder' | 'images';
  paths: string[];
  output_dir: string;
  language_hint?: LanguageHint;
  sfx_policy?: SfxPolicy;
  options: WebtoonSplitOptions;
}

export interface WebtoonSplitImportResult {
  book: BookSummary;
  report: WebtoonSplitReport;
}

export const bookshelfApi = {
  ...relocateApi,
  suggestBookTitle: (bookId: string, original: string, providerId: string | null, googleSearch = false, catalog?: string) =>
    invoke<{ title: string; original: string; id?: number; evidence?: { sources: [string, string][]; suggestions: string[] } }[]>('suggest_book_title', { bookId, original, providerId, googleSearch, catalog }),
  openGeminiWeb: () => invoke<void>('open_gemini_web'),
  saveBookTitles: (entries: { id: string; original: string; expected: string; title: string }[]) =>
    invoke<void>('save_book_titles', { entries }),
  createBook: (
    title: string,
    languageHint: LanguageHint,
    sfxPolicy: SfxPolicy,
    description?: string,
    tagIds?: string[],
  ) =>
    invoke<BookSummary>('create_book', {
      title,
      languageHint,
      sfxPolicy,
      description: description ?? null,
      tagIds: tagIds ?? null,
    }),

  updateBookMeta: (
    bookId: string,
    title: string,
    languageHint: LanguageHint,
    sfxPolicy: SfxPolicy,
    description?: string,
    tagIds?: string[],
    coverPageId?: string | null,
  ) =>
    invoke<BookSummary>('update_book_meta', {
      bookId,
      title,
      languageHint,
      sfxPolicy,
      description: description ?? null,
      tagIds: tagIds ?? null,
      coverPageId: coverPageId ?? null,
    }),

  batchDeleteBooks: (bookIds: string[]) =>
    invoke<BatchDeleteBooksResult>('batch_delete_books', { bookIds }),

  splitFolderChapters: (bookId: string) => invoke<number>('split_folder_chapters', { bookId }),
  listBookChapters: (bookId: string) =>
    invoke<ChapterSummary[]>('list_book_chapters', { bookId }),

  importChapterToBook: (
    bookId: string,
    title: string,
    sourceType: 'folder' | 'zip' | 'cbz' | 'pdf' | 'images',
    paths: string[],
  ) =>
    invoke<ChapterSummary>('import_chapter_to_book', {
      bookId,
      title,
      sourceType,
      paths,
    }),

  scanChaptersForBook: (bookId: string, paths: string[]) =>
    invoke<BatchChapterCandidate[]>('scan_chapters_for_book', { bookId, paths }),

  batchImportChaptersToBook: (
    bookId: string,
    items: { source_type: string; source_path: string; title: string }[],
    autoSort: boolean,
  ) =>
    invoke<BatchChapterImportResult>('batch_import_chapters_to_book', {
      bookId,
      items,
      autoSort,
    }),

  previewOrganizeBookChapters: (bookId: string) =>
    invoke<OrganizeChapterPreview[]>('preview_organize_book_chapters', { bookId }),

  applyOrganizeBookChapters: (
    bookId: string,
    items: { chapter_id: string; title: string }[],
    reorder: boolean,
  ) =>
    invoke<number>('apply_organize_book_chapters', { bookId, items, reorder }),

  renameChapter: (chapterId: string, title: string) =>
    invoke<void>('rename_chapter', { chapterId, title }),

  reorderChapters: (bookId: string, orderedChapterIds: string[]) =>
    invoke<void>('reorder_chapters', { bookId, orderedChapterIds }),

  previewArchiveOrder: (bookId: string) => invoke<ArchiveOrderSection[]>('preview_archive_order', { bookId }),

  applyArchiveOrder: (bookId: string, chapterId: string | null, token: string) =>
    invoke<number>('apply_archive_order', { bookId, chapterId, token }),

  deleteChapter: (chapterId: string) =>
    invoke<void>('delete_chapter', { chapterId }),

  listTags: () => invoke<TagItem[]>('list_tags'),

  upsertTag: (id: string | null, name: string, color: string) =>
    invoke<TagItem>('upsert_tag', { id, name, color }),

  deleteTag: (id: string) => invoke<void>('delete_tag', { id }),

  getOrCreateQuickWorkspace: () =>
    invoke<BookSummary>('get_or_create_quick_workspace'),

  resetQuickWorkspace: () =>
    invoke<BookSummary>('reset_quick_workspace'),

  promoteQuickWorkspace: (
    title: string,
    languageHint: LanguageHint,
    sfxPolicy: SfxPolicy,
    tagIds: string[],
  ) =>
    invoke<BookSummary>('promote_quick_workspace', {
      title,
      languageHint,
      sfxPolicy,
      tagIds,
    }),

  importDroppedPaths: (
    paths: string[],
    languageHint?: LanguageHint,
    sfxPolicy?: SfxPolicy,
    targetBookId?: string,
    chapterTitle?: string,
  ) =>
    invoke<BookSummary>('import_dropped_paths', {
      paths,
      languageHint: languageHint ?? null,
      sfxPolicy: sfxPolicy ?? null,
      targetBookId: targetBookId ?? null,
      chapterTitle: chapterTitle ?? null,
    }),

  smartSplitImportWebtoon: (input: WebtoonSplitImportInput) =>
    invoke<WebtoonSplitImportResult>('smart_split_import_webtoon', { input }),
};
