import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { BatchChapterImportDialog } from '@/components/bookshelf/BatchChapterImportDialog';
import { OrganizeChaptersDialog } from '@/components/bookshelf/OrganizeChaptersDialog';
import { formatChapterTitleByKind } from '@/lib/chapterTitleFormat';
import { api } from '@/lib/tauri';

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
vi.mock('@/lib/tauri', () => ({
  api: {
    scanChaptersForBook: vi.fn(),
    batchImportChaptersToBook: vi.fn(),
    previewOrganizeBookChapters: vi.fn(),
    applyOrganizeBookChapters: vi.fn(),
  },
}));

afterEach(() => { cleanup(); });
beforeEach(() => { vi.resetAllMocks(); });

describe('批量导入多话与章节整理界面', () => {
  it('formatChapterTitleByKind 保持规范话数纯净，不把副标题直接跟在话数后面', () => {
    expect(formatChapterTitleByKind('chapter', null, 12, 5, '12.5 雨夜')).toBe('第 12.5 话');
    expect(formatChapterTitleByKind('chapter', 2, 3, null, 'V2 C3')).toBe('第 2 卷 第 3 话');
    expect(formatChapterTitleByKind('volume', null, 1, null, '01')).toBe('第 1 卷');
    expect(formatChapterTitleByKind('extra', null, 1, null, 'Extra 1 后记')).toBe('番外 1');
  });

  it('BatchChapterImportDialog 正确区分新增/已存在/疑似同话、独立显示副标题并支持切换类型重算', async () => {
    vi.mocked(openDialog).mockResolvedValue('H:\\Manga\\Series');
    vi.mocked(api.scanChaptersForBook).mockResolvedValue([
      {
        source_type: 'folder', source_path: 'H:\\Manga\\Series\\ep01', display_rel: 'ep01',
        page_count: 20, kind: 'chapter', volume: null, main_num: 1, sub_num: null, subtitle: null,
        suggested_title: '第 1 话', logical_key: 'ch:1', status: 'exists_path',
        matched_chapter_title: '第 1 话', selected: false,
      },
      {
        source_type: 'folder', source_path: 'H:\\Manga\\Series\\02 - Awakening\\raw', display_rel: '02 - Awakening/raw',
        page_count: 24, kind: 'chapter', volume: null, main_num: 2, sub_num: null, subtitle: 'Awakening',
        suggested_title: '第 2 话', logical_key: 'ch:2', status: 'new',
        matched_chapter_title: null, selected: true,
      },
      {
        source_type: 'folder', source_path: 'H:\\Manga\\Series\\mirror\\ch01', display_rel: 'mirror/ch01',
        page_count: 20, kind: 'chapter', volume: null, main_num: 1, sub_num: null, subtitle: null,
        suggested_title: '第 1 话', logical_key: 'ch:1', status: 'duplicate_logical',
        matched_chapter_title: '第 1 话', selected: false,
      },
    ]);
    vi.mocked(api.batchImportChaptersToBook).mockResolvedValue({
      imported_count: 1, imported_pages: 24, skipped_existing: 0, failures: [],
    });

    const onImported = vi.fn().mockResolvedValue(undefined);
    render(
      <BatchChapterImportDialog
        bookId="b-1"
        bookTitle="测试漫画"
        onClose={vi.fn()}
        onImported={onImported}
        onNotify={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByText('扫描整本文件夹'));
    await screen.findByText('副标题：Awakening');

    const titleInput = screen.getByLabelText('章节标题 02 - Awakening/raw') as HTMLInputElement;
    expect(titleInput.value).toBe('第 2 话');
    expect((screen.getByLabelText('选择 ep01') as HTMLInputElement).disabled).toBe(true);
    expect((screen.getByLabelText('选择 mirror/ch01') as HTMLInputElement).checked).toBe(false);

    // 切换类型为「卷」后标题即时更新为「第 2 卷」
    fireEvent.change(screen.getByLabelText('章节类型 02 - Awakening/raw'), { target: { value: 'volume' } });
    expect(titleInput.value).toBe('第 2 卷');

    fireEvent.click(screen.getByText('确认批量导入 (1 话)'));
    await waitFor(() => expect(api.batchImportChaptersToBook).toHaveBeenCalledWith(
      'b-1',
      [{ source_type: 'folder', source_path: 'H:\\Manga\\Series\\02 - Awakening\\raw', title: '第 2 卷' }],
      true,
    ));
    expect(onImported).toHaveBeenCalled();
  });

  it('OrganizeChaptersDialog 预览并应用章节整理与逻辑重排', async () => {
    vi.mocked(api.previewOrganizeBookChapters).mockResolvedValue([
      {
        chapter_id: 'c2', current_title: 'Ch.01 Start', suggested_title: '第 1 话',
        source_path: 'H:\\M\\Ch.01', page_count: 18, kind: 'chapter',
        volume: null, main_num: 1, sub_num: null, subtitle: 'Start', from_order: 1, to_order: 0,
      },
      {
        chapter_id: 'c1', current_title: 'Ch.02 Next', suggested_title: '第 2 话',
        source_path: 'H:\\M\\Ch.02', page_count: 20, kind: 'chapter',
        volume: null, main_num: 2, sub_num: null, subtitle: 'Next', from_order: 0, to_order: 1,
      },
    ]);
    vi.mocked(api.applyOrganizeBookChapters).mockResolvedValue(2);
    const onApplied = vi.fn().mockResolvedValue(undefined);
    render(
      <OrganizeChaptersDialog
        bookId="b-1"
        bookTitle="测试漫画"
        onClose={vi.fn()}
        onApplied={onApplied}
        onNotify={vi.fn()}
      />,
    );
    await screen.findByText('#2 → #1');
    fireEvent.click(screen.getByText('应用整理 (2 章)'));
    await waitFor(() => expect(api.applyOrganizeBookChapters).toHaveBeenCalledWith(
      'b-1',
      [{ chapter_id: 'c2', title: '第 1 话' }, { chapter_id: 'c1', title: '第 2 话' }],
      true,
    ));
    expect(onApplied).toHaveBeenCalledWith(2);
  });
});
