import { useEffect, useRef } from 'react';
import type { MouseEvent as ReactMouseEvent, WheelEvent as ReactWheelEvent } from 'react';
import { ChevronLeft, ChevronRight } from 'lucide-react';
import { ReaderPageSurface } from '@/components/reader/ReaderPageSurface';
import { canStepSpread, getDoubleSpreadIndices } from '@/lib/readerLayout';
import { resolveClickTurnDelta } from '@/lib/readerPrefs';
import type { TypesetPolicy } from '@/lib/typesetPolicy';
import type { FontItem, IssueMarkerItem, PageItem, ReadingStateItem, RegionItem } from '@/lib/types';

interface ReaderPagedStageProps {
  pages: PageItem[];
  pageIdx: number;
  state: ReadingStateItem;
  coverSingle: boolean;
  regionsMap: Record<string, RegionItem[]>;
  issuesByPage: Map<string, IssueMarkerItem[]>;
  fonts: FontItem[];
  typesetPolicy: TypesetPolicy;
  showTranslated: boolean;
  pinMode: boolean;
  mouseClickTurn: boolean;
  mouseWheelTurn: boolean;
  onEnsureRegions: (pageId: string) => void;
  onPinAt: (pageId: string, pageIndex: number, nx: number, ny: number) => void;
  onStepPage: (delta: number) => void;
}

const EMPTY_REGIONS: RegionItem[] = [];
const EMPTY_ISSUES: IssueMarkerItem[] = [];
const WHEEL_TURN_COOLDOWN_MS = 220;
const OVERFLOW_EDGE_DWELL_MS = 160;

export function ReaderPagedStage(props: ReaderPagedStageProps) {
  const {
    pages, pageIdx, state, coverSingle, regionsMap, issuesByPage, fonts, typesetPolicy,
    showTranslated, pinMode, mouseClickTurn, mouseWheelTurn, onEnsureRegions, onPinAt, onStepPage,
  } = props;
  const stageRef = useRef<HTMLDivElement>(null);
  const lastWheelTurnRef = useRef(0);
  const lastScrollTimeRef = useRef(0);

  const rtl = state.read_direction === 'rtl';
  const leftDelta = rtl ? 1 : -1;
  const rightDelta = rtl ? -1 : 1;
  const canLeft = canStepSpread(pageIdx, leftDelta, pages.length, state.layout_mode, coverSingle);
  const canRight = canStepSpread(pageIdx, rightDelta, pages.length, state.layout_mode, coverSingle);

  useEffect(() => {
    if (stageRef.current) stageRef.current.scrollTop = 0;
  }, [pageIdx, state.book_id, state.layout_mode]);

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      if (document.querySelector('dialog[open]')) return;
      if (ev.ctrlKey || ev.altKey || ev.metaKey || ev.shiftKey) return;
      const target = ev.target as HTMLElement | null;
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable)) return;
      if (ev.key !== 'ArrowUp' && ev.key !== 'ArrowDown') return;
      const el = stageRef.current;
      if (!el) return;
      const noOverflow = el.scrollHeight <= el.clientHeight + 2;
      if (ev.key === 'ArrowDown') {
        const atBottom = el.scrollTop + el.clientHeight >= el.scrollHeight - 2;
        if (noOverflow || atBottom) {
          ev.preventDefault();
          onStepPage(1);
        } else if (document.activeElement !== el) {
          ev.preventDefault();
          el.scrollBy({ top: Math.max(120, el.clientHeight * 0.35), behavior: 'auto' });
        }
      } else {
        const atTop = el.scrollTop <= 2;
        if (noOverflow || atTop) {
          ev.preventDefault();
          onStepPage(-1);
        } else if (document.activeElement !== el) {
          ev.preventDefault();
          el.scrollBy({ top: -Math.max(120, el.clientHeight * 0.35), behavior: 'auto' });
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onStepPage]);

  const handleStageClick = (ev: ReactMouseEvent<HTMLDivElement>) => {
    if (pinMode || !mouseClickTurn || ev.button !== 0) return;
    if (window.getSelection()?.toString()) return;
    const target = ev.target as HTMLElement | null;
    if (target?.closest('button, input, select, textarea, a')) return;
    const rect = ev.currentTarget.getBoundingClientRect();
    if (rect.width <= 0) return;
    const delta = resolveClickTurnDelta((ev.clientX - rect.left) / rect.width, rtl);
    if (delta !== 0 && canStepSpread(pageIdx, delta, pages.length, state.layout_mode, coverSingle)) {
      onStepPage(delta);
    }
  };

  const handleStageScroll = () => {
    const el = stageRef.current;
    if (el && el.scrollHeight > el.clientHeight + 2) {
      lastScrollTimeRef.current = Date.now();
    }
  };

  const handleStageWheel = (ev: ReactWheelEvent<HTMLDivElement>) => {
    if (!mouseWheelTurn || ev.ctrlKey) return;
    const dy = ev.deltaMode === 1 ? ev.deltaY * 40 : ev.deltaMode === 2 ? ev.deltaY * 400 : ev.deltaY;
    if (Math.abs(dy) < 12) return;
    const el = stageRef.current;
    if (!el) return;
    const noOverflow = el.scrollHeight <= el.clientHeight + 2;
    const atTop = el.scrollTop <= 2;
    const atBottom = el.scrollTop + el.clientHeight >= el.scrollHeight - 2;
    const delta = dy > 0 && (noOverflow || atBottom)
      ? 1
      : dy < 0 && (noOverflow || atTop)
        ? -1
        : 0;
    if (delta === 0) return;
    const now = Date.now();
    if (!noOverflow && now - lastScrollTimeRef.current < OVERFLOW_EDGE_DWELL_MS) return;
    if (now - lastWheelTurnRef.current < WHEEL_TURN_COOLDOWN_MS) return;
    if (!canStepSpread(pageIdx, delta, pages.length, state.layout_mode, coverSingle)) return;
    lastWheelTurnRef.current = now;
    onStepPage(delta);
  };

  const handleMouseUp = (ev: ReactMouseEvent<HTMLDivElement>) => {
    if (ev.button === 3) {
      ev.preventDefault();
      if (canStepSpread(pageIdx, -1, pages.length, state.layout_mode, coverSingle)) onStepPage(-1);
    } else if (ev.button === 4) {
      ev.preventDefault();
      if (canStepSpread(pageIdx, 1, pages.length, state.layout_mode, coverSingle)) onStepPage(1);
    }
  };

  const handleAuxClick = (ev: ReactMouseEvent<HTMLDivElement>) => {
    if (ev.button === 3 || ev.button === 4) ev.preventDefault();
  };

  const spreadIndices =
    state.layout_mode === 'double' ? getDoubleSpreadIndices(pageIdx, pages.length, coverSingle) : [pageIdx];
  const spreadPages = spreadIndices.map((idx) => pages[idx]).filter((p): p is PageItem => Boolean(p));
  const ordered = spreadPages.length === 2 && rtl ? [spreadPages[1], spreadPages[0]] : spreadPages;

  return (
    <div className="group/stage relative flex flex-1 min-w-0 overflow-hidden rounded-xl bg-slate-950">
      <div
        ref={stageRef}
        tabIndex={0}
        onClick={handleStageClick}
        onScroll={handleStageScroll}
        onWheel={handleStageWheel}
        onMouseUp={handleMouseUp}
        onAuxClick={handleAuxClick}
        data-testid="reader-paged-stage"
        className={`flex flex-1 overflow-auto p-4 outline-none ${!pinMode && mouseClickTurn ? 'cursor-pointer' : ''}`}
      >
        <div className={`m-auto flex shrink-0 items-center justify-center gap-3 ${ordered.length === 2 ? 'w-full max-w-6xl' : 'w-full max-w-2xl'}`}>
          {ordered.map((p) => (
            <ReaderPageSurface
              key={p.id}
              page={p}
              regions={regionsMap[p.id] ?? EMPTY_REGIONS}
              issues={issuesByPage.get(p.id) ?? EMPTY_ISSUES}
              fonts={fonts}
              typesetPolicy={typesetPolicy}
              showTranslated={showTranslated}
              pinMode={pinMode}
              className={ordered.length === 2 ? 'w-1/2' : 'w-full'}
              onVisible={onEnsureRegions}
              onPinAt={onPinAt}
            />
          ))}
        </div>
      </div>

      {!pinMode && (
        <>
          <button
            type="button"
            disabled={!canLeft}
            onClick={() => onStepPage(leftDelta)}
            title={rtl ? '下一页 (RTL)' : '上一页'}
            aria-label={rtl ? '下一页' : '上一页'}
            className="absolute top-1/2 left-3 z-10 flex h-11 w-9 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full bg-slate-900/65 text-white opacity-0 shadow-lg backdrop-blur-xs transition-opacity group-hover/stage:opacity-100 hover:bg-slate-800/90 focus-visible:opacity-100 disabled:pointer-events-none disabled:opacity-0"
          >
            <ChevronLeft className="h-5 w-5" />
          </button>
          <button
            type="button"
            disabled={!canRight}
            onClick={() => onStepPage(rightDelta)}
            title={rtl ? '上一页 (RTL)' : '下一页'}
            aria-label={rtl ? '上一页' : '下一页'}
            className="absolute top-1/2 right-3 z-10 flex h-11 w-9 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full bg-slate-900/65 text-white opacity-0 shadow-lg backdrop-blur-xs transition-opacity group-hover/stage:opacity-100 hover:bg-slate-800/90 focus-visible:opacity-100 disabled:pointer-events-none disabled:opacity-0"
          >
            <ChevronRight className="h-5 w-5" />
          </button>
        </>
      )}
    </div>
  );
}
