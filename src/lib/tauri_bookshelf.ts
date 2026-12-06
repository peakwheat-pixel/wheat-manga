import { invoke } from '@tauri-apps/api/core';
import type { BookSummary, ChapterSummary, LanguageHint, SfxPolicy, TagItem } from './types';

export const bookshelfApi = {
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
    invoke<number>('batch_delete_books', { bookIds }),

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

  renameChapter: (chapterId: string, title: string) =>
    invoke<void>('rename_chapter', { chapterId, title }),

  reorderChapters: (bookId: string, orderedChapterIds: string[]) =>
    invoke<void>('reorder_chapters', { bookId, orderedChapterIds }),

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
};
