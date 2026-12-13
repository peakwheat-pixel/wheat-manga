import { useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import {
  CanvasContextMenu,
  type CanvasContextMenuHandle,
  type ContextMenuPayload,
} from '@/components/workbench/CanvasContextMenu';
import { CanvasTopBar } from '@/components/workbench/CanvasTopBar';
import { RawComparePane } from '@/components/workbench/RawComparePane';
import { selectionHasLockedRegion } from '@/components/workbench/regionLockCheck';
import { useCanvasViewport } from '@/components/workbench/useCanvasViewport';
import { WorkbenchCanvasStage } from '@/components/workbench/WorkbenchCanvasStage';
import { nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { TypesetPolicy } from '@/lib/typesetPolicy';
import type { WorkbenchCompareMode } from '@/lib/workbenchPrefs';
import type { BrushStrokePoint, FontItem, IssueMarkerItem, PageItem, RegionItem, WorkbenchToolMode } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchCanvasProps {
  activePage: PageItem | null;
  regions: RegionItem[];
  pageIssues: IssueMarkerItem[];
  fonts: FontItem[];
  typesetPolicy: TypesetPolicy;
  viewMode: 'raw' | 'clean';
  compareMode: WorkbenchCompareMode;
  showText: boolean;
  showBoxes: boolean;
  showIssues: boolean;
  toolMode: WorkbenchToolMode;
  brushRadiusNorm: number;
  selectedRegionIds: string[];
  focusedIssueId: string | null;
  focusPoint: { pageId: string; x: number; y: number; seq: number } | null;
  running: boolean;
  onViewModeChange: (mode: 'raw' | 'clean') => void;
  onCompareModeChange: (mode: WorkbenchCompareMode) => void;
  onToggleShowText: () => void;
  onToggleShowBoxes: () => void;
  onToggleShowIssues: () => void;
  onChangeFontSizeOffset: (next: number) => void;
  onResetFontSizeOffset: () => void;
  onChangeBoxPaddingPx: (next: number) => void;
  onResetBoxPaddingPx: () => void;
  onTestProvider?: () => void;
  onInspectLogs?: () => void;
  onBrushRadiusChange: (radius: number) => void;
  onSelectRegions: (ids: string[]) => void;
  onCommitRegionBox: (id: string, bbox: [number, number, number, number]) => void;
  onCreateRegionBox: (bbox: [number, number, number, number]) => void;
  onCommitBrushStroke: (points: BrushStrokePoint[], radiusNorm: number) => void;
  onExportCurrentPng: () => void;
  onPinIssueAt: (nx: number, ny: number, regionId?: string) => void;
  onFocusIssue: (issue: IssueMarkerItem) => void;
  onRevealSource: (pageId: string) => void;
  onReInpaintMissingPage: (pageId: string) => void;
  onMergeSelected: () => void;
  onReInpaintRegion: (regionId: string) => void;
  onRetranslateRegion: (regionId: string) => void;
  onSmartBreakRegion: (regionId: string) => void;
  onToggleRegionLock: (region: RegionItem, field: 'translation_locked' | 'inpaint_locked') => void;
  onDeleteRegions: (ids: string[]) => void;
  onEditRegionText?: (region: RegionItem) => void;
}

export function WorkbenchCanvas(props: WorkbenchCanvasProps) {
  const {
    activePage, regions, pageIssues, fonts, typesetPolicy, viewMode, compareMode,
    showText, showBoxes, showIssues, toolMode, brushRadiusNorm,
    selectedRegionIds, focusedIssueId, focusPoint, running,
    onViewModeChange, onCompareModeChange, onToggleShowText, onToggleShowBoxes,
    onToggleShowIssues, onChangeFontSizeOffset, onResetFontSizeOffset,
    onChangeBoxPaddingPx, onResetBoxPaddingPx, onTestProvider, onInspectLogs,
    onBrushRadiusChange, onSelectRegions, onCommitRegionBox,
    onCreateRegionBox, onCommitBrushStroke, onExportCurrentPng,
    onPinIssueAt, onFocusIssue, onRevealSource, onReInpaintMissingPage,
    onMergeSelected, onReInpaintRegion, onRetranslateRegion, onSmartBreakRegion,
    onToggleRegionLock, onDeleteRegions, onEditRegionText,
  } = props;

  const [peekRaw, setPeekRaw] = useState(false);
  const viewportRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<CanvasContextMenuHandle>(null);
  const [menuPayload, setMenuPayload] = useState<ContextMenuPayload | null>(null);

  const {
    natW, natH, setNatSize, vp, setVp, vpRef, spaceDown, toNorm,
    setZoom, fitToView, applyWheelAt, markManualViewport,
  } = useCanvasViewport(
    viewportRef,
    activePage?.id ?? '',
    activePage?.width ?? 800,
    activePage?.height ?? 1200,
    focusPoint,
    compareMode,
    (deltaY) => {
      if (toolMode !== 'restore_brush' && toolMode !== 'inpaint_brush') return false;
      const next = Math.min(0.1, Math.max(0.005, brushRadiusNorm + (deltaY < 0 ? 0.004 : -0.004)));
      onBrushRadiusChange(Number(next.toFixed(3)));
      return true;
    },
  );

  const zoomPct = Math.round(vp.zoom * 100);
  const fitViewRef = useRef(fitToView);
  const setZoomRef = useRef(setZoom);
  fitViewRef.current = fitToView;
  setZoomRef.current = setZoom;

  useEffect(() => {
    const onDown = (ev: KeyboardEvent) => {
      if (ev.defaultPrevented || ev.isComposing || document.querySelector('dialog[open]')) return;
      if (ev.ctrlKey || ev.altKey || ev.metaKey || ev.shiftKey) return;
      const el = ev.target as HTMLElement | null;
      if (el?.closest('input, textarea, select, [contenteditable], [popover]')) return;
      if (ev.code === 'Backquote') {
        setPeekRaw(true);
      } else if (ev.key === '0') {
        ev.preventDefault();
        fitViewRef.current();
      } else if (ev.key === '1') {
        ev.preventDefault();
        setZoomRef.current(1);
      }
    };
    const onUp = (ev: KeyboardEvent) => {
      if (ev.code === 'Backquote') setPeekRaw(false);
    };
    const onBlur = () => setPeekRaw(false);
    window.addEventListener('keydown', onDown);
    window.addEventListener('keyup', onUp);
    window.addEventListener('blur', onBlur);
    return () => {
      window.removeEventListener('keydown', onDown);
      window.removeEventListener('keyup', onUp);
      window.removeEventListener('blur', onBlur);
    };
  }, []);

  const effectiveMode = compareMode === 'single' ? (peekRaw ? 'raw' : viewMode) : (peekRaw ? 'raw' : 'clean');
  const rawSrc = activePage ? nmPageRawUrl(activePage.id) : '';
  const imageSrc = activePage
    ? effectiveMode === 'clean'
      ? nmPageCleanUrl(activePage.id, activePage.updated_at)
      : rawSrc
    : '';

  return (
    <Card className="flex flex-col overflow-hidden p-2.5">
      {activePage && (
        <>
          <CanvasTopBar
            activePage={activePage}
            viewMode={viewMode}
            compareMode={compareMode}
            showText={showText}
            showBoxes={showBoxes}
            showIssues={showIssues}
            zoomPct={zoomPct}
            fontSizeOffset={typesetPolicy.autoFontSize ? typesetPolicy.fontSizeOffset : null}
            boxPaddingPx={typesetPolicy.boxPaddingPx}
            running={running}
            onViewModeChange={onViewModeChange}
            onCompareModeChange={onCompareModeChange}
            onPeekRawChange={setPeekRaw}
            onToggleShowText={onToggleShowText}
            onToggleShowBoxes={onToggleShowBoxes}
            onToggleShowIssues={onToggleShowIssues}
            onChangeFontSizeOffset={onChangeFontSizeOffset}
            onResetFontSizeOffset={onResetFontSizeOffset}
            onChangeBoxPaddingPx={onChangeBoxPaddingPx}
            onResetBoxPaddingPx={onResetBoxPaddingPx}
            onZoomChange={setZoom}
            onFitView={() => fitToView()}
            onExportCurrentPng={onExportCurrentPng}
            onRevealSource={() => onRevealSource(activePage.id)}
          />

          {activePage.clean_file_missing && (
            <div className="mb-2 flex items-center justify-between rounded-md border border-amber-300 bg-amber-50 px-3 py-1.5 text-xs text-amber-800">
              <span>擦除底图缓存缺失，已自动回退显示原图。</span>
              <Button size="sm" variant="outline" disabled={running} onClick={() => onReInpaintMissingPage(activePage.id)}>
                一键补擦本页
              </Button>
            </div>
          )}
          {activePage.error_message && (
            <div className="mb-2 flex flex-wrap items-center justify-between gap-2 rounded-md border border-red-200 bg-[var(--danger-soft)] px-3 py-1.5 text-xs text-[var(--danger)]">
              <span className="min-w-0 flex-1 break-all">{activePage.error_message}</span>
              <div className="flex shrink-0 items-center gap-1.5">
                {onTestProvider && (
                  <Button size="sm" variant="outline" className="h-6 px-2 text-[11px]" onClick={onTestProvider}>
                    测试连接
                  </Button>
                )}
                {onInspectLogs && (
                  <Button size="sm" variant="outline" className="h-6 px-2 text-[11px]" onClick={onInspectLogs}>
                    查看日志
                  </Button>
                )}
              </div>
            </div>
          )}

          <div
            className={cn(
              'grid min-h-0 flex-1 gap-2',
              compareMode === 'side_by_side' && 'grid-cols-2 grid-rows-1',
              compareMode === 'top_bottom' && 'grid-cols-1 grid-rows-2',
              compareMode === 'single' && 'grid-cols-1 grid-rows-1',
            )}
          >
            {compareMode !== 'single' && (
              <RawComparePane
                imageSrc={rawSrc}
                natW={natW}
                natH={natH}
                vp={vp}
                spaceDown={spaceDown}
                onPanDelta={(tx, ty) => { markManualViewport(); setVp((p) => ({ ...p, tx, ty })); }}
                onWheelZoom={applyWheelAt}
              />
            )}

            <WorkbenchCanvasStage
              viewportRef={viewportRef}
              natW={natW}
              natH={natH}
              setNatSize={setNatSize}
              vp={vp}
              setVp={setVp}
              vpRef={vpRef}
              spaceDown={spaceDown}
              toNorm={toNorm}
              imageSrc={imageSrc}
              regions={regions}
              issues={pageIssues}
              fonts={fonts}
              typesetPolicy={typesetPolicy}
              toolMode={toolMode}
              brushRadiusNorm={brushRadiusNorm}
              selectedRegionIds={selectedRegionIds}
              focusedIssueId={focusedIssueId}
              pageLocked={activePage.page_locked}
              running={running}
              showText={showText}
              showBoxes={showBoxes}
              showIssues={showIssues}
              onSelectRegions={onSelectRegions}
              onCommitRegionBox={onCommitRegionBox}
              onCreateRegionBox={onCreateRegionBox}
              onCommitBrushStroke={onCommitBrushStroke}
              onPinIssueAt={(nx, ny) => onPinIssueAt(nx, ny)}
              onFocusIssue={onFocusIssue}
              onManualViewport={markManualViewport}
              onEditRegionText={onEditRegionText}
              onContextMenuAt={(clientX, clientY, normX, normY, region) => {
                const p = { clientX, clientY, normX, normY, region };
                setMenuPayload(p);
                menuRef.current?.openAt(p);
              }}
            />
          </div>

          <CanvasContextMenu
            ref={menuRef}
            payload={menuPayload}
            selectedCount={selectedRegionIds.length}
            selectionHasLock={selectionHasLockedRegion(regions, selectedRegionIds)}
            pageLocked={activePage.page_locked || running}
            onClose={() => setMenuPayload(null)}
            onRevealSource={() => onRevealSource(activePage.id)}
            onPinIssueHere={(nx, ny, rid) => onPinIssueAt(nx, ny, rid)}
            onMergeSelected={onMergeSelected}
            onReInpaint={onReInpaintRegion}
            onRetranslate={onRetranslateRegion}
            onSmartBreak={onSmartBreakRegion}
            onToggleLock={onToggleRegionLock}
            onDeleteRegion={(id) => onDeleteRegions([id])}
          />
        </>
      )}
    </Card>
  );
}
