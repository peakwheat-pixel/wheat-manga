import { useRef, useState } from 'react';
import { Columns2, Eye, FolderSearch, ImageDown, Maximize2, Rows2, Square, ZoomIn, ZoomOut } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import {
  CanvasContextMenu,
  type CanvasContextMenuHandle,
  type ContextMenuPayload,
} from '@/components/workbench/CanvasContextMenu';
import { RawComparePane } from '@/components/workbench/RawComparePane';
import { useCanvasViewport, type CanvasCompareMode } from '@/components/workbench/useCanvasViewport';
import { WorkbenchCanvasStage } from '@/components/workbench/WorkbenchCanvasStage';
import { nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { BrushStrokePoint, FontItem, IssueMarkerItem, PageItem, RegionItem, WorkbenchToolMode } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchCanvasProps {
  activePage: PageItem | null;
  regions: RegionItem[];
  pageIssues: IssueMarkerItem[];
  fonts: FontItem[];
  viewMode: 'raw' | 'clean';
  toolMode: WorkbenchToolMode;
  brushRadiusNorm: number;
  selectedRegionIds: string[];
  focusedIssueId: string | null;
  focusPoint: { pageId: string; x: number; y: number; seq: number } | null;
  running: boolean;
  onViewModeChange: (mode: 'raw' | 'clean') => void;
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
}

export function WorkbenchCanvas(props: WorkbenchCanvasProps) {
  const {
    activePage, regions, pageIssues, fonts, viewMode, toolMode, brushRadiusNorm,
    selectedRegionIds, focusedIssueId, focusPoint, running,
    onViewModeChange, onBrushRadiusChange, onSelectRegions, onCommitRegionBox,
    onCreateRegionBox, onCommitBrushStroke, onExportCurrentPng,
    onPinIssueAt, onFocusIssue, onRevealSource, onReInpaintMissingPage,
    onMergeSelected, onReInpaintRegion, onRetranslateRegion, onSmartBreakRegion,
    onToggleRegionLock, onDeleteRegions,
  } = props;

  const [peekRaw, setPeekRaw] = useState(false);
  const [compareMode, setCompareMode] = useState<CanvasCompareMode>('single');
  const [showText, setShowText] = useState(true);
  const [showBoxes, setShowBoxes] = useState(true);
  const [showIssues, setShowIssues] = useState(true);
  const viewportRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<CanvasContextMenuHandle>(null);
  const [menuPayload, setMenuPayload] = useState<ContextMenuPayload | null>(null);

  const {
    natW, natH, setNatSize, vp, setVp, vpRef, spaceDown, toNorm, setZoom, fitToView, applyWheelAt,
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
  const effectiveMode = compareMode === 'single' ? (peekRaw ? 'raw' : viewMode) : (peekRaw ? 'raw' : 'clean');
  const rawSrc = activePage ? nmPageRawUrl(activePage.id) : '';
  const imageSrc = activePage
    ? effectiveMode === 'clean'
      ? nmPageCleanUrl(activePage.id, activePage.updated_at)
      : rawSrc
    : '';

  return (
    <Card className="flex flex-col overflow-hidden p-3">
      {activePage && (
        <>
          <div className="mb-2 flex flex-wrap items-center justify-between gap-1.5 text-xs">
            <div className="flex flex-wrap items-center gap-1.5">
              {compareMode === 'single' && (
                <>
                  <Button size="sm" variant={viewMode === 'clean' ? 'primary' : 'outline'} onClick={() => onViewModeChange('clean')}>
                    擦除图
                  </Button>
                  <Button size="sm" variant={viewMode === 'raw' ? 'primary' : 'outline'} onClick={() => onViewModeChange('raw')}>
                    原图
                  </Button>
                </>
              )}
              <Button
                size="sm"
                variant="outline"
                onPointerDown={() => setPeekRaw(true)}
                onPointerUp={() => setPeekRaw(false)}
                onPointerLeave={() => setPeekRaw(false)}
              >
                <Eye className="h-3.5 w-3.5" />
                按住看原图
              </Button>
              <div className="flex items-center rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5">
                {([
                  ['single', '单画布', Square],
                  ['side_by_side', '左右对照', Columns2],
                  ['top_bottom', '上下对照', Rows2],
                ] as const).map(([m, label, Icon]) => (
                  <button
                    key={m}
                    type="button"
                    onClick={() => setCompareMode(m)}
                    className={cn(
                      'inline-flex items-center gap-1 rounded px-2 py-0.5 text-[11px] cursor-pointer',
                      compareMode === m ? 'bg-[var(--accent)] text-white font-medium' : 'text-[var(--ink-secondary)] hover:text-[var(--ink)]',
                    )}
                  >
                    <Icon className="h-3 w-3" />
                    {label}
                  </button>
                ))}
              </div>
              <Button size="sm" variant={showText ? 'secondary' : 'ghost'} onClick={() => setShowText((v) => !v)}>译文</Button>
              <Button size="sm" variant={showBoxes ? 'secondary' : 'ghost'} onClick={() => setShowBoxes((v) => !v)}>气泡框</Button>
              <Button size="sm" variant={showIssues ? 'secondary' : 'ghost'} onClick={() => setShowIssues((v) => !v)}>问题点</Button>
              <Badge tone="accent">译:{activePage.translate_status}</Badge>
              <Badge tone="success">擦:{activePage.inpaint_status}</Badge>
            </div>
            <div className="flex items-center gap-1">
              <Button size="sm" variant="ghost" onClick={() => setZoom((zoomPct - 15) / 100)} aria-label="缩小">
                <ZoomOut className="h-3.5 w-3.5" />
              </Button>
              <button type="button" onClick={() => setZoom(1)} className="min-w-11 text-center font-mono text-xs text-[var(--ink-secondary)] hover:text-[var(--ink)] cursor-pointer" title="点击重置为 100%">
                {zoomPct}%
              </button>
              <Button size="sm" variant="ghost" onClick={() => setZoom((zoomPct + 15) / 100)} aria-label="放大">
                <ZoomIn className="h-3.5 w-3.5" />
              </Button>
              <Button size="sm" variant="ghost" onClick={() => fitToView()} title="适应窗口">
                <Maximize2 className="h-3.5 w-3.5" />
              </Button>
              <Button size="sm" variant="outline" disabled={running} onClick={onExportCurrentPng} title="光栅化导出当前页 PNG">
                <ImageDown className="h-3.5 w-3.5" />
                导出当前页 PNG
              </Button>
              <Button size="sm" variant="ghost" onClick={() => onRevealSource(activePage.id)}>
                <FolderSearch className="h-3.5 w-3.5" />
                定位原图
              </Button>
            </div>
          </div>

          {activePage.clean_file_missing && (
            <div className="mb-2 flex items-center justify-between rounded-md border border-amber-300 bg-amber-50 px-3 py-1.5 text-xs text-amber-800">
              <span>擦除底图缓存缺失，已自动回退显示原图。</span>
              <Button size="sm" variant="outline" disabled={running} onClick={() => onReInpaintMissingPage(activePage.id)}>
                一键补擦本页
              </Button>
            </div>
          )}
          {activePage.error_message && (
            <div className="mb-2 rounded-md border border-red-200 bg-[var(--danger-soft)] px-3 py-1.5 text-xs text-[var(--danger)]">
              {activePage.error_message}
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
                onPanDelta={(tx, ty) => setVp((p) => ({ ...p, tx, ty }))}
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
