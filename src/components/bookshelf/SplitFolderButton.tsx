import { Button } from '@/components/ui/Button';
import { api } from '@/lib/tauri';
import { waitForReadingSaves } from '@/lib/readingSaves';
import type { BookSummary, ChapterSummary } from '@/lib/types';

export function SplitFolderButton({ book, chapters, busy, setBusy, loadChapters, onRefreshBooks, onNotify }: {
  book: BookSummary; chapters: ChapterSummary[]; busy: boolean;
  setBusy: (value: boolean) => void;
  loadChapters: (id: string) => Promise<void>;
  onRefreshBooks: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}) {
  if (book.source_type !== 'folder' || chapters.length !== 1 || chapters[0].source_path !== book.source_path) return null;
  return <Button size="sm" variant="outline" disabled={busy} onClick={async () => {
    if (!window.confirm('按现有页面所在目录拆分章节并自然排序？将先自动备份书库，保留译文和精修，不修改原图。')) return;
    setBusy(true);
    try {
      await waitForReadingSaves(book.id);
      const n = await api.splitFolderChapters(book.id);
      await loadChapters(book.id);
      await onRefreshBooks();
      onNotify('info', '已按目录分为 ' + n + ' 章');
    } catch (err) { window.alert(String(err)); }
    finally { setBusy(false); }
  }}>按文件夹分章</Button>;
}
