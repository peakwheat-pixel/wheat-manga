import {
  Bookmark,
  ChevronLeft,
  ChevronRight,
  Download,
  Eye,
  HelpCircle,
  MapPin,
  Maximize2,
  Minimize2,
  PanelLeft,
  Sparkles,
} from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import { canStepSpread } from '@/lib/readerLayout';
import { nonWebtoonDefaultDirection, type ReaderDefaultDirection } from '@/lib/readerPrefs';
import type { ChapterSummary, ReadingStateItem } from '@/lib/types';

interface ReaderToolbarProps {
  title: string;
  chapters: ChapterSummary[];
  activeChapterId: string | null;
  pageCount: number;
  pageIdx: number;
  state: ReadingStateItem;
  bookmarks: number[];
  showTranslated: boolean;
  coverSingle: boolean;
  pinMode: boolean;
  immersive: boolean;
  navOpen: boolean;
  defaultDirection: ReaderDefaultDirection;
  openIssueCount: number;
  onSaveState: (patch: Partial<ReadingStateItem>) => void;
  onJumpToPage: (idx: number) => void;
  onStepPage: (delta: number) => void;
  onToggleBookmark: () => void;
  onToggleTranslated: () => void;
  onToggleCoverSingle: () => void;
  onTogglePinMode: () => void;
  onToggleImmersive: () => void;
  onToggleNav: () => void;
  onOpenWorkbenchPage: () => void;
  onOpenExport: () => void;
  onOpenShortcuts: () => void;
}

export function ReaderToolbar(props: ReaderToolbarProps) {
  const {
    title, chapters, activeChapterId, pageCount, pageIdx, state, bookmarks, showTranslated, coverSingle, pinMode,
    immersive, navOpen, defaultDirection, openIssueCount, onSaveState, onJumpToPage, onStepPage, onToggleBookmark,
    onToggleTranslated, onToggleCoverSingle, onTogglePinMode, onToggleImmersive, onToggleNav,
    onOpenWorkbenchPage, onOpenExport, onOpenShortcuts,
  } = props;
  const isBookmarked = bookmarks.includes(pageIdx);
  const rtl = state.read_direction === 'rtl';
  const leftDelta = rtl ? 1 : -1;
  const rightDelta = rtl ? -1 : 1;

  return (
    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-2">
      <div className="min-w-0">
        <h1 className="truncate text-base font-bold text-[var(--ink)]" title={title}>阅读器 · {title}</h1>
        <p className="text-[11px] text-[var(--ink-muted)]">
          方向/布局/滚动进度按书记忆 · 键盘/鼠标翻页 · T 目录 · B 书签 · F 沉浸 · 待修问题 {openIssueCount} 项
        </p>
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        <Button
          size="sm"
          className="h-7 px-2 text-xs"
          variant={navOpen ? 'secondary' : 'outline'}
          onClick={onToggleNav}
          title="展开/收起目录与页面浏览 (T)"
        >
          <PanelLeft className="h-3.5 w-3.5" />
          目录/页面
        </Button>

        {chapters.length > 1 && (
          <Select
            className="h-7 max-w-44 text-xs"
            value={activeChapterId ?? ''}
            onChange={(e) => {
              const ch = chapters.find((c) => c.id === e.target.value);
              if (ch && ch.first_page_index != null) onJumpToPage(ch.first_page_index);
            }}
            aria-label="章节跳转"
          >
            <option value="">跳转章节 ({chapters.length})...</option>
            {chapters.map((ch) => (
              <option key={ch.id} value={ch.id} disabled={ch.first_page_index == null}>
                {ch.title} ({ch.page_count}页)
              </option>
            ))}
          </Select>
        )}

        <Select
          className="h-7 text-xs"
          value={state.read_direction}
          onChange={(e) => {
            const dir = e.target.value as ReadingStateItem['read_direction'];
            onSaveState(dir === 'webtoon' ? { read_direction: dir, layout_mode: 'strip' } : { read_direction: dir });
          }}
        >
          <option value="ltr">左翻 (LTR)</option>
          <option value="rtl">日漫右开 (RTL)</option>
          <option value="webtoon">条漫长卷</option>
        </Select>

        <Select
          className="h-7 text-xs"
          value={state.layout_mode}
          onChange={(e) => {
            const layout = e.target.value as ReadingStateItem['layout_mode'];
            // 条漫只配 webtoon 方向；改回单页 / 双页时回落到用户配置的默认非条漫方向（默认左翻）
            const patch: Partial<ReadingStateItem> = { layout_mode: layout };
            if (layout !== 'strip' && state.read_direction === 'webtoon') {
              patch.read_direction = nonWebtoonDefaultDirection(defaultDirection);
            }
            onSaveState(patch);
          }}
        >
          <option value="single">单页模式</option>
          <option value="double">双页对开</option>
          <option value="strip">条漫瀑布流</option>
        </Select>

        {state.layout_mode === 'double' && (
          <Button size="sm" className="h-7 px-2 text-xs" variant={coverSingle ? 'secondary' : 'outline'} onClick={onToggleCoverSingle} title="封面第 1 页单独展示，从第 2 页开始左右对开">
            封面单页
          </Button>
        )}

        {state.layout_mode !== 'strip' && (
          <div className="flex items-center gap-1">
            <Button size="sm" className="h-7 px-1.5" variant="outline" disabled={!canStepSpread(pageIdx, leftDelta, pageCount, state.layout_mode, coverSingle)} onClick={() => onStepPage(leftDelta)} title={rtl ? '下一页 (RTL)' : '上一页'}>
              <ChevronLeft className="h-3.5 w-3.5" />
            </Button>
            <span className="min-w-14 text-center font-mono text-xs text-[var(--ink-secondary)]">
              {pageCount > 0 ? `${pageIdx + 1} / ${pageCount}` : '0 / 0'}
            </span>
            <Button size="sm" className="h-7 px-1.5" variant="outline" disabled={!canStepSpread(pageIdx, rightDelta, pageCount, state.layout_mode, coverSingle)} onClick={() => onStepPage(rightDelta)} title={rtl ? '上一页 (RTL)' : '下一页'}>
              <ChevronRight className="h-3.5 w-3.5" />
            </Button>
          </div>
        )}

        <Button size="sm" className="h-7 px-2 text-xs" variant={showTranslated ? 'secondary' : 'outline'} onClick={onToggleTranslated}>
          <Eye className="h-3.5 w-3.5" />
          {showTranslated ? '译文版' : '对比原图'}
        </Button>

        <Button size="sm" className="h-7 px-2 text-xs" variant={isBookmarked ? 'primary' : 'outline'} onClick={onToggleBookmark} title="添加/移除书签 (B)">
          <Bookmark className="h-3.5 w-3.5" />
          书签
        </Button>

        {bookmarks.length > 0 && (
          <Select className="h-7 text-xs" value="" onChange={(e) => e.target.value && onJumpToPage(Number(e.target.value))}>
            <option value="">跳转书签 ({bookmarks.length})</option>
            {bookmarks.map((bIdx) => (
              <option key={bIdx} value={String(bIdx)}>第 {bIdx + 1} 页</option>
            ))}
          </Select>
        )}

        <Button size="sm" className="h-7 px-2 text-xs" variant={pinMode ? 'danger' : 'outline'} onClick={onTogglePinMode}>
          <MapPin className="h-3.5 w-3.5" />
          {pinMode ? '点击画面打点...' : '顺手打点'}
        </Button>

        <Button size="sm" className="h-7 px-2 text-xs" variant="outline" onClick={onOpenWorkbenchPage} title="携带当前页直达工作台精修">
          <Sparkles className="h-3.5 w-3.5" />
          去精修此页
        </Button>

        <Button size="sm" className="h-7 px-2 text-xs" variant="outline" onClick={onOpenExport}>
          <Download className="h-3.5 w-3.5" />
          导出
        </Button>

        <Button size="icon" className="h-7 w-7" variant="ghost" onClick={onToggleImmersive} title="切换沉浸模式 (F)">
          {immersive ? <Minimize2 className="h-3.5 w-3.5" /> : <Maximize2 className="h-3.5 w-3.5" />}
        </Button>

        <Button size="icon" className="h-7 w-7" variant="ghost" onClick={onOpenShortcuts} title="查看快捷键" aria-label="快捷键帮助">
          <HelpCircle className="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>
  );
}
