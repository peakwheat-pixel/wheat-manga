import { useEffect, useState } from 'react';
import { BookFormModal } from '@/components/bookshelf/BookFormModal';
import { ExportBookModal } from '@/components/export/ExportBookModal';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { GlossaryModal } from '@/components/workbench/GlossaryModal';
import { TextExchangeModal } from '@/components/workbench/TextExchangeModal';
import type { Snapshot } from '@/components/workbench/usePageHistory';
import { WorkbenchShortcutsDialog } from '@/components/workbench/WorkbenchShortcutsDialog';
import { api } from '@/lib/tauri';
import type { BookSummary, IssueMarkerItem, PageItem, TagItem } from '@/lib/types';

interface WorkbenchModalsProps {
  activeBook: BookSummary;
  pages: PageItem[];
  issues: IssueMarkerItem[];
  providerId: string;
  glossaryOpen: boolean;
  exportOpen: boolean;
  textExchangeOpen: boolean;
  shortcutsOpen: boolean;
  promoteOpen: boolean;
  resetConfirmOpen: boolean;
  onCloseGlossary: () => void;
  onCloseExport: () => void;
  onCloseTextExchange: () => void;
  onCloseShortcuts: () => void;
  onClosePromote: () => void;
  onCloseResetConfirm: () => void;
  onConfirmResetQuick: () => Promise<void>;
  onPushHistory: (pageId: string, snap: Snapshot) => void;
  onAfterTextImport: () => Promise<void>;
  onRefreshBooks: () => Promise<void>;
  onSelectBook: (bookId: string) => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function WorkbenchModals({
  activeBook,
  pages,
  issues,
  providerId,
  glossaryOpen,
  exportOpen,
  textExchangeOpen,
  shortcutsOpen,
  promoteOpen,
  resetConfirmOpen,
  onCloseGlossary,
  onCloseExport,
  onCloseTextExchange,
  onCloseShortcuts,
  onClosePromote,
  onCloseResetConfirm,
  onConfirmResetQuick,
  onPushHistory,
  onAfterTextImport,
  onRefreshBooks,
  onSelectBook,
  onNotify,
}: WorkbenchModalsProps) {
  const [tags, setTags] = useState<TagItem[]>([]);

  useEffect(() => {
    if (!promoteOpen) return;
    // 标签列表读不出来要说一声，否则用户分不清「没有标签」和「加载失败」
    void api.listTags().then(setTags).catch((err) => onNotify('error', `标签列表加载失败：${String(err)}`));
  }, [promoteOpen]);

  return (
    <>
      <GlossaryModal
        open={glossaryOpen}
        bookId={activeBook.id}
        providerId={providerId || undefined}
        onClose={onCloseGlossary}
        onNotify={onNotify}
      />

      <ExportBookModal
        open={exportOpen}
        book={activeBook}
        onClose={onCloseExport}
        onNotify={onNotify}
      />

      <TextExchangeModal
        open={textExchangeOpen}
        book={activeBook}
        pages={pages}
        issues={issues}
        onPushHistory={onPushHistory}
        onAfterImport={onAfterTextImport}
        onClose={onCloseTextExchange}
        onNotify={onNotify}
      />

      <WorkbenchShortcutsDialog open={shortcutsOpen} onClose={onCloseShortcuts} />

      <BookFormModal
        mode={promoteOpen ? { kind: 'promote', book: activeBook } : null}
        tags={tags}
        onClose={onClosePromote}
        onSaved={async (saved) => { await onRefreshBooks(); onSelectBook(saved.id); }}
        onNotify={onNotify}
      />

      <ConfirmDialog
        open={resetConfirmOpen}
        title="清空快速翻译工作区？"
        description="将移除快速区内的所有页面、气泡和擦除缓存（不会删除磁盘原文件）。"
        confirmLabel="确认清空"
        cancelLabel="取消"
        destructive
        onCancel={onCloseResetConfirm}
        onConfirm={() => void onConfirmResetQuick()}
      />
    </>
  );
}
