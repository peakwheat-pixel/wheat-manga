import { invoke } from '@tauri-apps/api/core';

export interface BookSourceHealth {
  book_missing: boolean;
  missing_chapter_ids: string[];
  missing_page_count: number;
  book_source_type: string;
  book_source_path: string;
  suggested_old_base: string;
}

export interface RelocatePlanItem {
  chapter_id: string | null;
  chapter_title: string;
  source_type: string;
  old_path: string;
  new_path: string;
  total_pages: number;
  matched_pages: number;
  missing_samples: string[];
}

export interface RelocatePreview {
  book_id: string;
  scope: 'book' | 'chapter';
  old_base_path: string;
  new_base_path: string;
  total_pages: number;
  matched_pages: number;
  missing_pages: number;
  missing_samples: string[];
  affected_chapters: number;
  can_apply: boolean;
  conflict_book_title: string | null;
  items: RelocatePlanItem[];
}

export interface RelocateApplyResult {
  updated_books: number;
  updated_chapters: number;
  updated_pages: number;
}

export interface PrefixMigrateBookPreview {
  book_id: string;
  title: string;
  old_path: string;
  new_path: string;
  total_pages: number;
  matched_pages: number;
  missing_pages: number;
  affected_chapters: number;
  conflict: boolean;
}

export const relocateApi = {
  inspectBookSources: (bookId: string) =>
    invoke<BookSourceHealth>('inspect_book_sources', { bookId }),

  previewRelocateSource: (bookId: string, chapterId: string | null, newPath: string) =>
    invoke<RelocatePreview>('preview_relocate_source', { bookId, chapterId, newPath }),

  applyRelocateSource: (bookId: string, chapterId: string | null, newPath: string) =>
    invoke<RelocateApplyResult>('apply_relocate_source', { bookId, chapterId, newPath }),

  previewMigrateSourcePrefix: (oldPrefix: string, newPrefix: string) =>
    invoke<PrefixMigrateBookPreview[]>('preview_migrate_source_prefix', { oldPrefix, newPrefix }),

  applyMigrateSourcePrefix: (oldPrefix: string, newPrefix: string, bookIds: string[]) =>
    invoke<RelocateApplyResult>('apply_migrate_source_prefix', { oldPrefix, newPrefix, bookIds }),
};
