import { useCallback, useEffect, useRef, useState } from 'react';
import { AppShell, type ToastItem } from '@/components/AppShell';
import { ErrorBoundary } from '@/components/ErrorBoundary';
import { useDesktop } from '@/lib/desktop';
import { currentActivity } from '@/lib/workbenchActivity';
import { api } from '@/lib/tauri';
import type { AppInfo, BookSummary, NavTab } from '@/lib/types';
import { BookshelfPage } from '@/pages/BookshelfPage';
import { ReaderPage } from '@/pages/ReaderPage';
import { SettingsPage } from '@/pages/SettingsPage';
import { WorkbenchPage } from '@/pages/WorkbenchPage';

export default function App() {
  const [activeTab, setActiveTab] = useState<NavTab>('bookshelf');
  const [books, setBooks] = useState<BookSummary[]>([]);
  const [selectedBookId, setSelectedBookId] = useState<string | null>(null);
  const [workbenchTargetPage, setWorkbenchTargetPage] = useState<{ bookId: string; pageIndex: number; seq: number } | null>(null);
  const [readerTargetPage, setReaderTargetPage] = useState<{ bookId: string; pageIndex: number; seq: number } | null>(null);
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [toast, setToast] = useState<ToastItem | null>(null);
  const toastSeqRef = useRef(0);

  const notify = useCallback((kind: 'info' | 'error', text: string) => {
    setToast({ id: ++toastSeqRef.current, kind, text });
  }, []);

  useDesktop(notify);

  const refreshAll = useCallback(async () => {
    try {
      const [info, bookList] = await Promise.all([api.getAppInfo(), api.listBooks()]);
      setAppInfo(info);
      setBooks(bookList);
      setSelectedBookId((prev) => {
        if (prev && bookList.some((b) => b.id === prev)) return prev;
        return bookList[0]?.id ?? null;
      });
    } catch (err) {
      notify('error', String(err));
    }
  }, [notify]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  const openWorkbench = (bookId: string, pageIndex?: number) => {
    setSelectedBookId(bookId);
    if (typeof pageIndex === 'number') {
      setWorkbenchTargetPage({ bookId, pageIndex, seq: Date.now() });
    }
    setActiveTab('workbench');
  };

  const openReader = (bookId: string, pageIndex?: number) => {
    setSelectedBookId(bookId);
    if (typeof pageIndex === 'number') {
      setReaderTargetPage({ bookId, pageIndex, seq: Date.now() });
    }
    setActiveTab('reader');
  };

  const openQuickWorkspace = async () => {
    try {
      const ws = await api.getOrCreateQuickWorkspace();
      await refreshAll();
      setSelectedBookId(ws.id);
      setActiveTab('workbench');
    } catch (err) {
      notify('error', String(err));
    }
  };

  const openWorkbenchAtPage = (bookId: string, pageIndex: number) => {
    setSelectedBookId(bookId);
    setWorkbenchTargetPage({ bookId, pageIndex, seq: Date.now() });
    setActiveTab('workbench');
  };

  return (
    <AppShell
      activeTab={activeTab}
      onTabChange={(tab) => {
        // 整卷导出的会话在后端持有全局锁，弹窗被切走后没人收尾，所以导出进行中同样不许切页
        const activity = currentActivity();
        if (activity === 'saving' || activity === 'exporting') {
          notify('info', activity === 'saving' ? '正在保存精修，请稍后切换页面。' : '正在导出，请稍后切换页面。');
          return;
        }
        setActiveTab(tab);
        if (tab === 'bookshelf') {
          void refreshAll();
        }
      }}
      appInfo={appInfo}
      toast={toast}
      onDismissToast={() => setToast(null)}
    >
      {activeTab === 'bookshelf' && (
        <ErrorBoundary scope="书架">
          <BookshelfPage
            books={books}
            onRefreshBooks={refreshAll}
            onOpenWorkbench={openWorkbench}
            onOpenReader={openReader}
            onOpenQuickWorkspace={openQuickWorkspace}
            onNotify={notify}
          />
        </ErrorBoundary>
      )}
      {activeTab === 'workbench' && (
        <ErrorBoundary key={selectedBookId} scope="工作台">
          <WorkbenchPage key={selectedBookId}
            books={books}
            selectedBookId={selectedBookId}
            targetPage={workbenchTargetPage}
            onConsumeTargetPage={() => setWorkbenchTargetPage(null)}
            onSelectBook={setSelectedBookId}
            onRefreshBooks={refreshAll}
            onNotify={notify}
            debugThrow={appInfo?.debug_throw_workbench === true}
          />
        </ErrorBoundary>
      )}
      {activeTab === 'reader' && (
        <ErrorBoundary key={selectedBookId} scope="阅读器">
          <ReaderPage key={selectedBookId}
            books={books}
            selectedBookId={selectedBookId}
            targetPage={readerTargetPage}
            onConsumeTargetPage={() => setReaderTargetPage(null)}
            onSelectBook={setSelectedBookId}
            onOpenWorkbenchAtPage={openWorkbenchAtPage}
            onNotify={notify}
          />
        </ErrorBoundary>
      )}
      {activeTab === 'settings' && (
        <ErrorBoundary scope="设置">
          <SettingsPage appInfo={appInfo} onRefreshAll={refreshAll} onNotify={notify} />
        </ErrorBoundary>
      )}
    </AppShell>
  );
}
