import { useCallback, useRef, useState } from 'react';
import { api } from '@/lib/tauri';
import type { ChapterSummary, PageItem, PipelineProgressEvent } from '@/lib/types';

const PROGRESS_RELOAD_INTERVAL_MS = 4000;

/** 书页与章节列表同步：单飞防重入 + 翻译中途单页增量更新，消除数千页轮询互踩导致页面归零 */
export function useBookPagesSync(
  selectedBookId: string | null,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [chapters, setChapters] = useState<ChapterSummary[]>([]);
  const pagesRef = useRef<PageItem[]>([]);
  pagesRef.current = pages;

  const bookIdRef = useRef<string | null>(selectedBookId);
  bookIdRef.current = selectedBookId;
  const pagesSeqRef = useRef(0);
  const inFlightBookRef = useRef<string | null>(null);
  const pendingForceRef = useRef(false);
  const lastReloadAtRef = useRef(0);

  const loadBookPages = useCallback(async (bid: string, force = false) => {
    if (!force && inFlightBookRef.current === bid) return;
    if (force && inFlightBookRef.current === bid) {
      pendingForceRef.current = true;
      return;
    }
    const seq = ++pagesSeqRef.current;
    inFlightBookRef.current = bid;
    pendingForceRef.current = false;
    lastReloadAtRef.current = Date.now();
    try {
      const [list, chs] = await Promise.all([api.listBookPages(bid), api.listBookChapters(bid)]);
      if (seq === pagesSeqRef.current && bookIdRef.current === bid) {
        setPages(list);
        setChapters(chs);
      }
    } catch (err) {
      if (bookIdRef.current === bid) onNotify('error', String(err));
    } finally {
      if (inFlightBookRef.current === bid) {
        inFlightBookRef.current = null;
      }
      if (pendingForceRef.current && bookIdRef.current === bid) {
        pendingForceRef.current = false;
        void loadBookPages(bid, true);
      }
    }
  }, [onNotify]);

  const resetPagesState = useCallback(() => {
    pagesSeqRef.current += 1;
    inFlightBookRef.current = null;
    pendingForceRef.current = false;
    lastReloadAtRef.current = 0;
    setPages([]);
    setChapters([]);
  }, []);

  const patchPageFromProgress = useCallback((ev: PipelineProgressEvent) => {
    const pid = ev.page_id;
    const sk = ev.step_key;
    const st = ev.step_status;
    if (!pid || !sk || (st !== 'done' && st !== 'failed' && st !== 'skipped')) return;
    setPages((cur) => {
      const idx = cur.findIndex((p) => p.id === pid);
      if (idx < 0) return cur;
      const p = cur[idx];
      let next: PageItem | null = null;
      if (sk === 'translate') {
        if (st === 'done' || st === 'skipped') {
          const ts = st === 'skipped' ? 'skipped' : 'done';
          const whole = p.inpaint_status === 'done' || p.inpaint_status === 'skipped' ? 'done' : p.status;
          next = { ...p, translate_status: ts, status: whole, error_stage: null, error_message: null };
        } else if (st === 'failed') {
          next = { ...p, translate_status: 'failed', status: 'failed', error_stage: 'translate', error_message: ev.message };
        }
      } else if (sk === 'inpaint') {
        if (st === 'done' || st === 'skipped') {
          const is = st === 'skipped' ? 'skipped' : 'done';
          const whole = p.translate_status === 'done' || p.translate_status === 'skipped' ? 'done' : 'inpainted';
          next = { ...p, inpaint_status: is, status: whole };
        } else if (st === 'failed') {
          next = { ...p, inpaint_status: 'failed', status: 'failed', error_stage: 'inpaint', error_message: ev.message };
        }
      }
      if (!next) return cur;
      const copy = cur.slice();
      copy[idx] = next;
      return copy;
    });
  }, []);

  const scheduleProgressReload = useCallback((bid: string) => {
    if (inFlightBookRef.current === bid) return;
    const now = Date.now();
    if (pagesRef.current.length === 0 || now - lastReloadAtRef.current >= PROGRESS_RELOAD_INTERVAL_MS) {
      void loadBookPages(bid);
    }
  }, [loadBookPages]);

  return {
    pages,
    chapters,
    setPages,
    loadBookPages,
    resetPagesState,
    patchPageFromProgress,
    scheduleProgressReload,
  };
}
