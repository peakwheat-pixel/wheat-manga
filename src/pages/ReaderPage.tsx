import { useCallback, useEffect, useState } from 'react';
import { BookOpen, MapPin, Minimize2 } from 'lucide-react';
import { ExportBookModal } from '@/components/export/ExportBookModal';
import { ReaderNavPanel } from '@/components/reader/ReaderNavPanel';
import { ReaderPageView } from '@/components/reader/ReaderPageView';
import { ReaderToolbar } from '@/components/reader/ReaderToolbar';
import { useReaderState } from '@/components/reader/useReaderState';
import { WorkbenchShortcutsDialog } from '@/components/workbench/WorkbenchShortcutsDialog';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Input, Select } from '@/components/ui/Input';
import type { BookSummary, IssueKind } from '@/lib/types';

interface ReaderPageProps {
  books: BookSummary[];
  selectedBookId: string | null;
  targetPage?: { bookId: string; pageIndex: number; seq: number } | null;
  onConsumeTargetPage?: () => void;
  onSelectBook: (bookId: string) => void;
  onOpenWorkbenchAtPage: (bookId: string, pageIndex: number) => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function ReaderPage({
  books,
  selectedBookId,
  targetPage,
  onConsumeTargetPage,
  onSelectBook,
  onOpenWorkbenchAtPage,
  onNotify,
}: ReaderPageProps) {
  const st = useReaderState(selectedBookId, onNotify);
  const [pinKind, setPinKind] = useState<IssueKind>('typeset');
  const [pinNote, setPinNote] = useState('');
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const activeBook = books.find((b) => b.id === selectedBookId) ?? null;

  useEffect(() => {
    if (!targetPage || targetPage.bookId !== selectedBookId || st.pages.length === 0 || !st.state) return;
    st.jumpToPage(targetPage.pageIndex);
    onConsumeTargetPage?.();
  }, [targetPage?.seq, selectedBookId, st.pages.length, !!st.state, onConsumeTargetPage]);

  const handlePinAt = useCallback((pageId: string, pageIndex: number, posX: number, posY: number) => {
    st.setPendingPin({ pageId, pageIndex, posX, posY });
  }, [st.setPendingPin]);

  const handleScrollMemory = useCallback((scroll_offset_y: number, current_page_index: number) => {
    void st.saveState({ scroll_offset_y, current_page_index });
  }, [st.saveState]);

  if (!activeBook || !st.state) {
    return (
      <Card className="flex flex-col items-center justify-center p-14 text-center">
        <BookOpen className="h-10 w-10 text-[var(--ink-muted)]" />
        <p className="mt-3 text-sm font-medium text-[var(--ink)]">请先从书架打开一本漫画开始阅读</p>
        {books.length > 0 && (
          <Select className="mt-4 w-64" value="" onChange={(e) => e.target.value && onSelectBook(e.target.value)}>
            <option value="">选择书籍...</option>
            {books.map((b) => (
              <option key={b.id} value={b.id}>{b.title}</option>
            ))}
          </Select>
        )}
      </Card>
    );
  }

  return (
    <div className="relative flex h-full flex-col gap-3">
      {!st.immersive ? (
        <ReaderToolbar
          title={activeBook.title}
          chapters={st.chapters}
          activeChapterId={st.pages[st.pageIdx]?.chapter_id ?? null}
          pageCount={st.pages.length}
          pageIdx={st.pageIdx}
          state={st.state}
          bookmarks={st.bookmarks}
          showTranslated={st.showTranslated}
          coverSingle={st.coverSingle}
          pinMode={st.pinMode}
          immersive={st.immersive}
          navOpen={st.navOpen}
          defaultDirection={st.readerPrefs.defaultDirection}
          openIssueCount={st.issues.filter((i) => i.state === 'open').length}
          onSaveState={(patch) => void st.saveState(patch)}
          onJumpToPage={st.jumpToPage}
          onStepPage={st.stepPage}
          onToggleBookmark={() => st.toggleBookmark(st.pageIdx)}
          onToggleTranslated={() => st.setShowTranslated((v) => !v)}
          onToggleCoverSingle={() => st.setCoverSingle((v) => !v)}
          onTogglePinMode={() => { st.setPinMode((v) => !v); st.setPendingPin(null); }}
          onToggleImmersive={() => st.setImmersive(true)}
          onToggleNav={() => st.setNavOpen((v) => !v)}
          onOpenWorkbenchPage={() => onOpenWorkbenchAtPage(activeBook.id, st.pageIdx)}
          onOpenExport={() => st.setExportOpen(true)}
          onOpenShortcuts={() => setShortcutsOpen(true)}
        />
      ) : (
        <div className="absolute top-3 right-5 z-20 flex items-center gap-2 rounded-lg bg-slate-900/80 px-3 py-1.5 text-xs text-white shadow backdrop-blur-xs">
          <span>第 {st.pageIdx + 1} / {st.pages.length} 页</span>
          <Button size="sm" variant="ghost" className="text-white hover:bg-white/15" onClick={() => st.setImmersive(false)}>
            <Minimize2 className="h-3.5 w-3.5" />
            退出沉浸 (F)
          </Button>
        </div>
      )}

      {st.pendingPin && (
        <div className="flex flex-wrap items-center gap-2 rounded-lg border border-rose-300 bg-rose-50 px-3 py-2 text-xs text-rose-900">
          <MapPin className="h-4 w-4 shrink-0 text-rose-600" />
          <span>
            第 {st.pendingPin.pageIndex + 1} 页 ({Math.round(st.pendingPin.posX * 100)}%, {Math.round(st.pendingPin.posY * 100)}%)
          </span>
          <Select className="h-7 w-24 text-xs" value={pinKind} onChange={(e) => setPinKind(e.target.value as IssueKind)}>
            <option value="typeset">排版</option>
            <option value="translation">译文</option>
            <option value="inpaint">擦除</option>
            <option value="ocr">识别</option>
            <option value="other">其他</option>
          </Select>
          <Input
            className="h-7 flex-1 min-w-44 text-xs"
            value={pinNote}
            placeholder="填写待修问题备注，回车保存..."
            onChange={(e) => setPinNote(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                void st.submitPinIssue(pinKind, pinNote);
                setPinNote('');
              }
            }}
          />
          <Button size="sm" variant="primary" onClick={() => { void st.submitPinIssue(pinKind, pinNote); setPinNote(''); }}>
            保存打点
          </Button>
          <Button size="sm" variant="ghost" onClick={() => { st.setPendingPin(null); st.setPinMode(false); }}>
            取消
          </Button>
        </div>
      )}

      <div className="flex min-h-0 flex-1 gap-3">
        {!st.immersive && st.navOpen && (
          <ReaderNavPanel
            pages={st.pages}
            chapters={st.chapters}
            pageIdx={st.pageIdx}
            bookmarks={st.bookmarks}
            issues={st.issues}
            activeTab={st.navTab}
            onChangeTab={st.setNavTab}
            onJumpToPage={st.jumpToPage}
            onClose={() => st.setNavOpen(false)}
          />
        )}

        <ReaderPageView
          pages={st.pages}
          pageIdx={st.pageIdx}
          state={st.state}
          coverSingle={st.coverSingle}
          jumpTarget={st.jumpTarget}
          regionsMap={st.regionsMap}
          issues={st.issues}
          fonts={st.fonts}
          typesetPolicy={st.typesetPolicy}
          showTranslated={st.showTranslated}
          pinMode={st.pinMode}
          readerPrefs={st.readerPrefs}
          onEnsureRegions={st.ensurePageRegions}
          onPinAt={handlePinAt}
          onScrollMemory={handleScrollMemory}
          onStepPage={st.stepPage}
        />
      </div>

      <ExportBookModal
        open={st.exportOpen}
        book={activeBook}
        onClose={() => st.setExportOpen(false)}
        onNotify={onNotify}
      />

      <WorkbenchShortcutsDialog open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
    </div>
  );
}
