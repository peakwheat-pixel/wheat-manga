import {
  Bookmark,
  ChevronLeft,
  ChevronRight,
  Download,
  Eye,
  MapPin,
  Maximize2,
  Minimize2,
  Sparkles,
} from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import type { ReadingStateItem } from '@/lib/types';

interface ReaderToolbarProps {
  title: string;
  pageCount: number;
  pageIdx: number;
  state: ReadingStateItem;
  bookmarks: number[];
  showTranslated: boolean;
  pinMode: boolean;
  immersive: boolean;
  openIssueCount: number;
  onSaveState: (patch: Partial<ReadingStateItem>) => void;
  onStepPage: (delta: number) => void;
  onToggleBookmark: () => void;
  onToggleTranslated: () => void;
  onTogglePinMode: () => void;
  onToggleImmersive: () => void;
  onOpenWorkbenchPage: () => void;
  onOpenExport: () => void;
}

export function ReaderToolbar(props: ReaderToolbarProps) {
  const {
    title, pageCount, pageIdx, state, bookmarks, showTranslated, pinMode,
    immersive, openIssueCount, onSaveState, onStepPage, onToggleBookmark,
    onToggleTranslated, onTogglePinMode, onToggleImmersive, onOpenWorkbenchPage, onOpenExport,
  } = props;
  const isBookmarked = bookmarks.includes(pageIdx);
  const rtl = state.read_direction === 'rtl';

  return (
    <div className="flex flex-wrap items-center justify-between gap-2">
      <div>
        <h1 className="text-lg font-bold text-[var(--ink)]">阅读器 · {title}</h1>
        <p className="text-xs text-[var(--ink-muted)]">
          方向/布局/滚动进度按书记忆 · 快捷键：←→ 翻页 · B 书签 · F 沉浸 · 待修问题 {openIssueCount} 项
        </p>
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        <Select
          className="h-8 text-xs"
          value={state.read_direction}
          onChange={(e) => {
            const dir = e.target.value as ReadingStateItem['read_direction'];
            onSaveState(dir === 'webtoon' ? { read_direction: dir, layout_mode: 'strip' } : { read_direction: dir });
          }}
        >
          <option value="rtl">日漫右开 (RTL)</option>
          <option value="ltr">左翻 (LTR)</option>
          <option value="webtoon">条漫长卷</option>
        </Select>

        <Select
          className="h-8 text-xs"
          value={state.layout_mode}
          onChange={(e) => onSaveState({ layout_mode: e.target.value as ReadingStateItem['layout_mode'] })}
        >
          <option value="single">单页模式</option>
          <option value="double">双页对开</option>
          <option value="strip">条漫瀑布流</option>
        </Select>

        {state.layout_mode !== 'strip' && (
          <div className="flex items-center gap-1">
            <Button size="sm" variant="outline" disabled={rtl ? pageIdx >= pageCount - 1 : pageIdx <= 0} onClick={() => onStepPage(rtl ? 1 : -1)} title={rtl ? '下一页 (RTL)' : '上一页'}>
              <ChevronLeft className="h-3.5 w-3.5" />
            </Button>
            <span className="min-w-14 text-center text-xs font-medium text-[var(--ink-secondary)]">
              {pageCount > 0 ? `${pageIdx + 1} / ${pageCount}` : '0 / 0'}
            </span>
            <Button size="sm" variant="outline" disabled={rtl ? pageIdx <= 0 : pageIdx >= pageCount - 1} onClick={() => onStepPage(rtl ? -1 : 1)} title={rtl ? '上一页 (RTL)' : '下一页'}>
              <ChevronRight className="h-3.5 w-3.5" />
            </Button>
          </div>
        )}

        <Button size="sm" variant={showTranslated ? 'secondary' : 'outline'} onClick={onToggleTranslated}>
          <Eye className="h-3.5 w-3.5" />
          {showTranslated ? '译文版' : '对比原图'}
        </Button>

        <Button size="sm" variant={isBookmarked ? 'primary' : 'outline'} onClick={onToggleBookmark} title="添加/移除书签 (B)">
          <Bookmark className="h-3.5 w-3.5" />
          书签
        </Button>

        {bookmarks.length > 0 && (
          <Select className="h-8 text-xs" value="" onChange={(e) => e.target.value && onSaveState({ current_page_index: Number(e.target.value), scroll_offset_y: 0 })}>
            <option value="">跳转书签 ({bookmarks.length})</option>
            {bookmarks.map((bIdx) => (
              <option key={bIdx} value={String(bIdx)}>第 {bIdx + 1} 页</option>
            ))}
          </Select>
        )}

        <Button size="sm" variant={pinMode ? 'danger' : 'outline'} onClick={onTogglePinMode}>
          <MapPin className="h-3.5 w-3.5" />
          {pinMode ? '点击画面打点...' : '顺手打点'}
        </Button>

        <Button size="sm" variant="outline" onClick={onOpenWorkbenchPage} title="携带当前页直达工作台精修">
          <Sparkles className="h-3.5 w-3.5" />
          去精修此页
        </Button>

        <Button size="sm" variant="outline" onClick={onOpenExport}>
          <Download className="h-3.5 w-3.5" />
          导出
        </Button>

        <Button size="sm" variant="ghost" onClick={onToggleImmersive} title="切换沉浸模式 (F)">
          {immersive ? <Minimize2 className="h-3.5 w-3.5" /> : <Maximize2 className="h-3.5 w-3.5" />}
        </Button>
      </div>
    </div>
  );
}
