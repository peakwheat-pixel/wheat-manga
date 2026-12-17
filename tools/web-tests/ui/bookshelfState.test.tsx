import { useState } from 'react';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { BookCard } from '@/components/bookshelf/BookCard';
import { BookDetailModal } from '@/components/bookshelf/BookDetailModal';
import { BookshelfPage } from '@/pages/BookshelfPage';
import { trackReadingSave } from '@/lib/readingSaves';
import { api } from '@/lib/tauri';
import type { BookSummary, ChapterSummary } from '@/lib/types';

vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
vi.mock('@/lib/tauri', () => ({
  api: {
    listTags: vi.fn(), getSettingsMap: vi.fn(), batchDeleteBooks: vi.fn(),
    listBookChapters: vi.fn(), reorderChapters: vi.fn(), deleteChapter: vi.fn(),
  },
}));

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; };
});
beforeEach(() => {
  vi.mocked(api.listTags).mockResolvedValue([]);
  vi.mocked(api.getSettingsMap).mockResolvedValue({});
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });

const book = (id: string, title: string): BookSummary => ({
  id, title, source_type: 'folder', source_path: id, language_hint: 'ja',
  page_count: 0, cover_page_id: null, sfx_policy: 'skip', description: '',
  is_quick_workspace: false, chapter_count: 0, tags: [], done_count: 0,
  failed_count: 0, created_at: '', updated_at: '',
});

function confirmDialog(label: string) {
  const dialog = screen.getByRole('button', { name: label }).closest('dialog')!;
  // jsdom does not complete the native form method="dialog" submit.
  dialog.open = false;
  dialog.returnValue = 'confirm';
  fireEvent(dialog, new Event('close'));
}

it('部分批量移除后刷新书架，并保留每本失败书籍的原因', async () => {
  const failedBook = book('protected', '保留的书');
  const initialBooks = [book('first', '第一本书'), failedBook, book('last', '最后一本书')];
  const notify = vi.fn();
  const refreshed = vi.fn();
  vi.mocked(api.batchDeleteBooks).mockResolvedValue({
    removed_book_ids: ['first', 'last'],
    failures: [{ book_id: 'protected', error: '缓存仍由其他来源引用' }],
  });
  function Shelf() {
    const [books, setBooks] = useState(initialBooks);
    return <BookshelfPage books={books}
      onRefreshBooks={async () => { refreshed(); setBooks([failedBook]); }}
      onOpenWorkbench={() => {}} onOpenReader={() => {}}
      onOpenQuickWorkspace={async () => {}} onNotify={notify} />;
  }
  render(<Shelf />);
  fireEvent.click(screen.getByRole('button', { name: '批量管理' }));
  screen.getAllByTitle('点击勾选/取消').forEach((card) => fireEvent.click(card));
  fireEvent.click(screen.getByRole('button', { name: '批量移除 (3)' }));
  confirmDialog('确认批量移除');

  await screen.findByText('《保留的书》：缓存仍由其他来源引用');
  expect(api.batchDeleteBooks).toHaveBeenCalledWith(['first', 'protected', 'last']);
  expect(refreshed).toHaveBeenCalledOnce();
  expect(screen.queryByRole('heading', { name: '第一本书' })).toBeNull();
  expect(screen.queryByRole('heading', { name: '最后一本书' })).toBeNull();
  expect(screen.getByRole('heading', { name: '保留的书' })).toBeTruthy();
  expect(notify).toHaveBeenCalledWith('error', '已移除 2 本书籍，1 本移除失败');
});

it.each(['重排', '删除'])('章节%s等待在途阅读进度保存', async (action) => {
  const source = { ...book('source', '测试书'), page_count: 2, chapter_count: 2 };
  const chapters: ChapterSummary[] = ['甲', '乙'].map((title, i) => ({
    id: `chapter-${i}`, book_id: source.id, title, sort_order: i,
    source_type: 'folder', source_path: `folder-${i}`, page_count: 1, done_count: 0,
    failed_count: 0, first_page_index: i, created_at: '', updated_at: '',
  }));
  vi.mocked(api.listBookChapters).mockResolvedValue(chapters);
  vi.mocked(api.reorderChapters).mockResolvedValue();
  vi.mocked(api.deleteChapter).mockResolvedValue();
  let finish!: () => void;
  void trackReadingSave(source.id, new Promise<void>((resolve) => { finish = resolve; }));
  render(<BookDetailModal book={source} onClose={() => {}} onEditBook={() => {}}
    onOpenWorkbench={() => {}} onOpenReader={() => {}} onExportBook={() => {}}
    onRefreshBooks={async () => {}} onNotify={() => {}} />);
  await screen.findByText('乙');
  if (action === '重排') {
    fireEvent.click(screen.getAllByTitle('上移')[1]);
    expect(api.reorderChapters).not.toHaveBeenCalled();
    await act(async () => { finish(); });
    await waitFor(() => expect(api.reorderChapters).toHaveBeenCalledWith(source.id, ['chapter-1', 'chapter-0']));
  } else {
    fireEvent.click(screen.getAllByTitle('删除章节')[0]);
    confirmDialog('删除');
    expect(api.deleteChapter).not.toHaveBeenCalled();
    await act(async () => { finish(); });
    await waitFor(() => expect(api.deleteChapter).toHaveBeenCalledWith('chapter-0'));
  }
});

it('紧凑书架卡片正确折叠多余标签、避免大页数未完成虚报 100% 并透传操作', () => {
  const onOpenWorkbench = vi.fn();
  const onOpenReader = vi.fn();
  const onOpenDetail = vi.fn();
  const onEditBook = vi.fn();
  const onRequestDelete = vi.fn();
  const bigBook: BookSummary = {
    ...book('big', 'Original Manga Title'),
    chinese_title: '超长中文译名测试书目',
    page_count: 10000,
    done_count: 9999,
    chapter_count: 72,
    failed_count: 3,
    tags: ['日漫', '精修', '全彩', '连载中', '收藏'].map((name, i) => ({
      id: `t${i}`,
      name,
      color: '#1d4ed8',
      created_at: '',
    })),
  };
  render(
    <BookCard
      book={bigBook}
      index={0}
      batchMode={false}
      checked={false}
      onToggleChecked={() => {}}
      onOpenDetail={onOpenDetail}
      onOpenWorkbench={onOpenWorkbench}
      onOpenReader={onOpenReader}
      onEditBook={onEditBook}
      onRequestDelete={onRequestDelete}
    />,
  );
  expect(screen.getByText('已译 9999/10000')).toBeTruthy();
  expect(screen.getByText('99%')).toBeTruthy();
  expect(screen.getByText('失败 3')).toBeTruthy();
  expect(screen.getByTitle('点击查看书籍详情与章节（失败 3 页）')).toBeTruthy();
  expect(screen.getByText('+2')).toBeTruthy();
  expect(screen.queryByText('连载中')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: '工作台' }));
  fireEvent.click(screen.getByRole('button', { name: '阅读' }));
  fireEvent.click(screen.getByRole('button', { name: '详情与章节' }));
  fireEvent.click(screen.getByRole('button', { name: '编辑信息' }));
  fireEvent.click(screen.getByRole('button', { name: '从书架移除' }));
  expect(onOpenWorkbench).toHaveBeenCalledWith('big');
  expect(onOpenReader).toHaveBeenCalledWith('big');
  expect(onOpenDetail).toHaveBeenCalledWith(bigBook);
  expect(onEditBook).toHaveBeenCalledWith(bigBook);
  expect(onRequestDelete).toHaveBeenCalledWith(bigBook);
});
