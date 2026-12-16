import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { IssueMarkersPanel } from '@/components/workbench/IssueMarkersPanel';
import { RegionInspector } from '@/components/workbench/RegionInspector';
import { RegionListPanel } from '@/components/workbench/RegionListPanel';
import type { RegionUpdate } from '@/components/workbench/regionPatch';
import type { TypesetPolicy } from '@/lib/typesetPolicy';
import type { BookSummary, FontItem, IssueKind, IssueMarkerItem, IssueState, LanguageHint, PageItem, RegionItem, SfxPolicy } from '@/lib/types';

interface WorkbenchRightPanelProps {
  activeBook: BookSummary | null;
  rightTab: 'inspector' | 'list' | 'issues';
  regions: RegionItem[];
  selectedRegionIds: string[];
  fonts: FontItem[];
  typesetPolicy: TypesetPolicy;
  settingsMap: Record<string, unknown>;
  pages: PageItem[];
  activePage: PageItem | null;
  issues: IssueMarkerItem[];
  focusedIssueId: string | null;
  pendingPin: { posX: number; posY: number; regionId?: string } | null;
  blocked: boolean;
  canQueueLayout: boolean;
  busyRegionId: string | null;
  hasHttpInpaint: boolean;
  onTabChange: (tab: 'inspector' | 'list' | 'issues') => void;
  onSelectRegions: (ids: string[]) => void;
  onUpdateRegion: RegionUpdate;
  onLivePreviewChange: (region: RegionItem | null) => void;
  registerInspectorFlush: (fn: (() => Promise<void>) | null) => void;
  onApplyStyleToPage: (r: RegionItem, includeFontSize?: boolean) => Promise<void> | void;
  onSmartBreak: (rid: string, stripOnly?: boolean) => void;
  onReInpaint: (rid: string, engine?: 'lama' | 'http_plugin') => void;
  onOcrRegion: (rid: string) => void;
  onRetranslate: (rid: string) => void;
  onMergeSelected: () => void;
  onDeleteSelected: () => void;
  onUpdateSetting: (key: string, value: unknown) => void;
  onChangeFontSizeOffset: (val: number) => void;
  onResetFontSizeOffset: () => void;
  onChangeBoxPaddingPx: (val: number) => void;
  onResetBoxPaddingPx: () => void;
  onApplyTypesetToAll: (scope: 'page' | 'book', overrideManual: boolean) => void;
  onUpdateBookOptions?: (languageHint: LanguageHint, sfxPolicy: SfxPolicy) => void;
  onCancelPin: () => void;
  onCreateIssue: (input: { kind: IssueKind; note: string; posX: number | null; posY: number | null; regionId?: string | null }) => Promise<boolean>;
  /** 透传给字体选择器：外置字体加载失败时提示 */
  onNotify?: (kind: 'info' | 'error', text: string) => void;
  onUpdateIssue: (id: string, kind: IssueKind, note: string, state: IssueState) => void;
  onDeleteIssue: (id: string) => void;
  onJumpToIssue: (issue: IssueMarkerItem) => void;
}

export function WorkbenchRightPanel(props: WorkbenchRightPanelProps) {
  const {
    activeBook, rightTab, regions, selectedRegionIds, fonts, typesetPolicy, settingsMap, pages, activePage, issues, focusedIssueId,
    pendingPin, blocked, canQueueLayout, busyRegionId, hasHttpInpaint, onTabChange, onSelectRegions,
    onUpdateRegion, onLivePreviewChange, registerInspectorFlush, onApplyStyleToPage,
    onSmartBreak, onReInpaint, onOcrRegion, onRetranslate, onMergeSelected, onDeleteSelected,
    onUpdateSetting, onChangeFontSizeOffset, onResetFontSizeOffset, onChangeBoxPaddingPx, onResetBoxPaddingPx,
    onApplyTypesetToAll, onUpdateBookOptions,
    onCancelPin, onCreateIssue, onUpdateIssue, onDeleteIssue, onJumpToIssue, onNotify,
  } = props;

  const pageLocked = activePage?.page_locked ?? false;
  const openCount = issues.filter((i) => i.state === 'open').length;

  return (
    <Card className="flex flex-col overflow-hidden">
      <div className="flex items-center gap-1 border-b border-[var(--border)] px-2 py-1.5">
        {([
          ['inspector', selectedRegionIds.length === 0 ? '翻译设置' : '精修属性'],
          ['list', `气泡 (${regions.length})`],
          ['issues', `问题 (${openCount})`],
        ] as const).map(([key, label]) => (
          <Button key={key} size="sm" variant={rightTab === key ? 'primary' : 'ghost'} onClick={() => onTabChange(key)}>
            {label}
          </Button>
        ))}
      </div>

      {rightTab === 'inspector' && (
        <RegionInspector
          activeBook={activeBook} hasActivePage={activePage !== null}
          regions={regions} selectedIds={selectedRegionIds} fonts={fonts} typesetPolicy={typesetPolicy} settingsMap={settingsMap}
          pageLocked={pageLocked} running={blocked} busyRegionId={busyRegionId}
          canQueueLayout={canQueueLayout}
          onUpdateRegion={onUpdateRegion} onLivePreviewChange={onLivePreviewChange}
          registerFlush={registerInspectorFlush} onApplyStyleToPage={onApplyStyleToPage}
          onSmartBreak={(rid) => onSmartBreak(rid, false)} onStripBreaks={(rid) => onSmartBreak(rid, true)}
          onReInpaint={onReInpaint} onOcrRegion={onOcrRegion} onRetranslate={onRetranslate}
          hasHttpInpaint={hasHttpInpaint} onMergeSelected={onMergeSelected} onDeleteSelected={onDeleteSelected}
          onUpdateSetting={onUpdateSetting} onChangeFontSizeOffset={onChangeFontSizeOffset}
          onResetFontSizeOffset={onResetFontSizeOffset} onChangeBoxPaddingPx={onChangeBoxPaddingPx}
          onResetBoxPaddingPx={onResetBoxPaddingPx} onApplyTypesetToAll={onApplyTypesetToAll}
          onUpdateBookOptions={onUpdateBookOptions}
          onNotify={onNotify}
        />
      )}

      {rightTab === 'list' && (
        <RegionListPanel
          regions={regions} selectedIds={selectedRegionIds} pageLocked={pageLocked || blocked}
          busyRegionId={busyRegionId} typesetPolicy={typesetPolicy} onSelectRegions={onSelectRegions}
          onMergeSelected={onMergeSelected} onDeleteSelected={onDeleteSelected}
          onReInpaint={(rid) => onReInpaint(rid)} onOcrRegion={onOcrRegion} onRetranslate={onRetranslate}
        />
      )}

      {rightTab === 'issues' && (
        <IssueMarkersPanel
          issues={issues} pages={pages} activePageId={activePage?.id ?? null} focusedIssueId={focusedIssueId}
          pendingPin={pendingPin} onCancelPin={onCancelPin} onCreateIssue={onCreateIssue}
          onUpdateIssue={onUpdateIssue} onDeleteIssue={onDeleteIssue} onJumpToIssue={onJumpToIssue}
        />
      )}
    </Card>
  );
}
