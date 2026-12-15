import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { open } from '@tauri-apps/plugin-dialog';
import { suggestWebtoonSplitOutputDir } from '@/components/bookshelf/WebtoonSplitImportDialog';
import { BookshelfPage } from '@/pages/BookshelfPage';
import { api } from '@/lib/tauri';
import type { BookSummary } from '@/lib/types';

vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
vi.mock('@/lib/tauri', () => ({
  api: {
    listTags: vi.fn(),
    getSettingsMap: vi.fn(),
    smartSplitImportWebtoon: vi.fn(),
  },
}));

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; };
});
beforeEach(() => {
  vi.mocked(api.listTags).mockResolvedValue([]);
  vi.mocked(api.getSettingsMap).mockResolvedValue({ 'default.sfx_policy': 'skip' });
});
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

it('正确推导条漫文件夹与散图的独立输出目录', () => {
  expect(suggestWebtoonSplitOutputDir('folder', ['G:\\Manga\\韩漫A\\'])).toBe('G:\\Manga\\韩漫A_smart_split');
  expect(suggestWebtoonSplitOutputDir('folder', ['/data/webtoon/ep1/'])).toBe('/data/webtoon/ep1_smart_split');
  expect(suggestWebtoonSplitOutputDir('folder', ['G:\\'])).toBe('G:\\webtoon_smart_split');
  expect(suggestWebtoonSplitOutputDir('images', ['G:\\Manga\\第1话\\001.jpg', 'G:\\Manga\\第1话\\002.jpg'])).toBe('G:\\Manga\\第1话_smart_split');
  expect(suggestWebtoonSplitOutputDir('images', ['G:\\001.jpg'])).toBe('G:\\webtoon_smart_split');
});

it('可通过书架快速导入菜单打开条漫智能切图弹窗并完成切图导入', async () => {
  const notify = vi.fn();
  const refresh = vi.fn().mockResolvedValue(undefined);
  const createdBook: BookSummary = {
    id: 'b-split',
    title: '韩漫测试',
    source_type: 'folder',
    source_path: 'G:\\Manga\\韩漫测试_smart_split',
    language_hint: 'ko',
    page_count: 6,
    cover_page_id: null,
    sfx_policy: 'skip',
    description: '',
    is_quick_workspace: false,
    chapter_count: 2,
    tags: [],
    done_count: 0,
    failed_count: 0,
    created_at: '',
    updated_at: '',
  };
  vi.mocked(open).mockResolvedValueOnce('G:\\Manga\\韩漫测试');
  vi.mocked(api.smartSplitImportWebtoon).mockResolvedValue({
    book: createdBook,
    report: {
      output_dir: 'G:\\Manga\\韩漫测试_smart_split',
      input_image_count: 4,
      output_image_count: 6,
      passthrough_count: 1,
      solid_seam_cuts: 3,
      low_grad_cuts: 0,
      fallback_cuts: 0,
      chapter_dirs: 2,
    },
  });

  render(
    <BookshelfPage
      books={[]}
      onRefreshBooks={refresh}
      onOpenWorkbench={() => {}}
      onOpenReader={() => {}}
      onOpenQuickWorkspace={async () => {}}
      onNotify={notify}
    />,
  );

  fireEvent.click(screen.getByRole('button', { name: '快速导入成书' }));
  fireEvent.click(screen.getByRole('button', { name: '条漫智能切图并导入' }));
  fireEvent.click(screen.getByRole('button', { name: '选择条漫文件夹（保留分章）' }));

  const outInput = (await screen.findByLabelText('2. 切图另存目录（将新建或使用空目录）')) as HTMLInputElement;
  expect(outInput.value).toBe('G:\\Manga\\韩漫测试_smart_split');

  fireEvent.change(screen.getByLabelText('语言预设'), { target: { value: 'ko' } });
  fireEvent.click(screen.getByRole('button', { name: '开始智能切图并导入' }));

  await waitFor(() => {
    expect(api.smartSplitImportWebtoon).toHaveBeenCalledWith({
      source_type: 'folder',
      paths: ['G:\\Manga\\韩漫测试'],
      output_dir: 'G:\\Manga\\韩漫测试_smart_split',
      language_hint: 'ko',
      sfx_policy: 'skip',
      options: {
        merge_first: true,
        target_height: 5000,
        min_height: 2400,
        max_height: 10000,
        hard_max_height: 20000,
        output_format: 'auto',
      },
    });
  });

  expect(refresh).toHaveBeenCalledOnce();
  expect(notify).toHaveBeenCalledWith('info', '已智能切图导入《韩漫测试》：4→6 张（纯色留白 3 刀，2 章）');
});
