import { useCallback, useEffect, useRef, useState } from 'react';
import { AppShell, type ToastItem } from '@/components/AppShell';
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
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [toast, setToast] = useState<ToastItem | null>(null);
  const toastSeqRef = useRef(0);

  const notify = useCallback((kind: 'info' | 'error', text: string) => {
    setToast({ id: ++toastSeqRef.current, kind, text });
  }, []);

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

  const openWorkbench = (bookId: string) => {
    setSelectedBookId(bookId);
    setActiveTab('workbench');
  };

  const openReader = (bookId: string) => {
    setSelectedBookId(bookId);
    setActiveTab('reader');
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
        if (currentActivity() === 'saving') {
          notify('info', '正在保存精修，请稍后切换页面。');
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
        <BookshelfPage
          books={books}
          onRefreshBooks={refreshAll}
          onOpenWorkbench={openWorkbench}
          onOpenReader={openReader}
          onNotify={notify}
        />
      )}
      {activeTab === 'workbench' && (
        <WorkbenchPage key={selectedBookId}
          books={books}
          selectedBookId={selectedBookId}
          targetPage={workbenchTargetPage}
          onConsumeTargetPage={() => setWorkbenchTargetPage(null)}
          onSelectBook={setSelectedBookId}
          onNotify={notify}
        />
      )}
      {activeTab === 'reader' && (
        <ReaderPage key={selectedBookId}
          books={books}
          selectedBookId={selectedBookId}
          onSelectBook={setSelectedBookId}
          onOpenWorkbenchAtPage={openWorkbenchAtPage}
          onNotify={notify}
        />
      )}
      {activeTab === 'settings' && (
        <SettingsPage appInfo={appInfo} onRefreshAll={refreshAll} onNotify={notify} />
      )}
    </AppShell>
  );
}
