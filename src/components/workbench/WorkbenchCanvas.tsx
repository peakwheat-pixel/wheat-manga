import { useCallback, useRef, useState } from 'react';
import { Eye, FolderSearch, Maximize2, ZoomIn, ZoomOut } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import {
  CanvasContextMenu,
  type CanvasContextMenuHandle,
  type ContextMenuPayload,
} from '@/components/workbench/CanvasContextMenu';
import { WorkbenchCanvasStage } from '@/components/workbench/WorkbenchCanvasStage';
import { nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { FontItem, IssueMarkerItem, PageItem, RegionItem, WorkbenchToolMode } from '@/lib/types';

interface WorkbenchCanvasProps {
  activePage: PageItem | null;
  regions: RegionItem[];
  pageIssues: IssueMarkerItem[];
  fonts: FontItem[];
  viewMode: 'raw' | 'clean';
  toolMode: WorkbenchToolMode;
  selectedRegionIds: string[];
  focusedIssueId: string | null;
  focusPoint: { pageId: string; x: number; y: number; seq: number } | null;
  running: boolean;
  onViewModeChange: (mode: 'raw' | 'clean') => void;
  onSelectRegions: (ids: string[]) => void;
  onCommitRegionBox: (id: string, bbox: [number, number, number, number]) => void;
  onCreateRegionBox: (bbox: [number, number, number, number]) => void;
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
    activePage, regions, pageIssues, fonts, viewMode, toolMode, selectedRegionIds,
    focusedIssueId, focusPoint, running, onViewModeChange, onSelectRegions, onCommitRegionBox,
    onCreateRegionBox, onPinIssueAt, onFocusIssue, onRevealSource, onReInpaintMissingPage,
    onMergeSelected, onReInpaintRegion, onRetranslateRegion, onSmartBreakRegion,
    onToggleRegionLock, onDeleteRegions,
  } = props;

  const [peekRaw, setPeekRaw] = useState(false);
  const [showText, setShowText] = useState(true);
  const [showBoxes, setShowBoxes] = useState(true);
  const [showIssues, setShowIssues] = useState(true);
  const [zoomPct, setZoomPct] = useState(60);
  const zoomCtrlRef = useRef<{ setZoom: (z: number) => void; fit: () => void }>({ setZoom: () => undefined, fit: () => undefined });
  const menuRef = useRef<CanvasContextMenuHandle>(null);
  const [menuPayload, setMenuPayload] = useState<ContextMenuPayload | null>(null);

  const handleZoomReport = useCallback((z: number, ctrl: { setZoom: (v: number) => void; fit: () => void }) => {
    setZoomPct(Math.round(z * 100));
    zoomCtrlRef.current = ctrl;
  }, []);

  const effectiveMode = peekRaw ? 'raw' : viewMode;
  const imageSrc = activePage
    ? effectiveMode === 'clean'
      ? nmPageCleanUrl(activePage.id, activePage.updated_at)
      : nmPageRawUrl(activePage.id)
    : '';

  return (
    <Card className="flex flex-col overflow-hidden p-3">
      {activePage && (
        <>
          <div className="mb-2 flex flex-wrap items-center justify-between gap-1.5 text-xs">
            <div className="flex flex-wrap items-center gap-1.5">
              <Button size="sm" variant={viewMode === 'clean' ? 'primary' : 'outline'} onClick={() => onViewModeChange('clean')}>
                擦除图
              </Button>
              <Button size="sm" variant={viewMode === 'raw' ? 'primary' : 'outline'} onClick={() => onViewModeChange('raw')}>
                原图
              </Button>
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
              <Button size="sm" variant={showText ? 'secondary' : 'ghost'} onClick={() => setShowText((v) => !v)}>译文</Button>
              <Button size="sm" variant={showBoxes ? 'secondary' : 'ghost'} onClick={() => setShowBoxes((v) => !v)}>气泡框</Button>
              <Button size="sm" variant={showIssues ? 'secondary' : 'ghost'} onClick={() => setShowIssues((v) => !v)}>问题点</Button>
              <Badge tone="accent">译:{activePage.translate_status}</Badge>
              <Badge tone="success">擦:{activePage.inpaint_status}</Badge>
            </div>
            <div className="flex items-center gap-1">
              <Button size="sm" variant="ghost" onClick={() => zoomCtrlRef.current.setZoom((zoomPct - 15) / 100)} aria-label="缩小">
                <ZoomOut className="h-3.5 w-3.5" />
              </Button>
              <button type="button" onClick={() => zoomCtrlRef.current.setZoom(1)} className="min-w-11 text-center font-mono text-xs text-[var(--ink-secondary)] hover:text-[var(--ink)] cursor-pointer" title="点击重置为 100%">
                {zoomPct}%
              </button>
              <Button size="sm" variant="ghost" onClick={() => zoomCtrlRef.current.setZoom((zoomPct + 15) / 100)} aria-label="放大">
                <ZoomIn className="h-3.5 w-3.5" />
              </Button>
              <Button size="sm" variant="ghost" onClick={() => zoomCtrlRef.current.fit()} title="适应窗口">
                <Maximize2 className="h-3.5 w-3.5" />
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

          <WorkbenchCanvasStage
            pageId={activePage.id}
            imageSrc={imageSrc}
            pageWidth={activePage.width}
            pageHeight={activePage.height}
            regions={regions}
            issues={pageIssues}
            fonts={fonts}
            toolMode={toolMode}
            selectedRegionIds={selectedRegionIds}
            focusedIssueId={focusedIssueId}
            focusPoint={focusPoint}
            pageLocked={activePage.page_locked}
            running={running}
            showText={showText}
            showBoxes={showBoxes}
            showIssues={showIssues}
            onSelectRegions={onSelectRegions}
            onCommitRegionBox={onCommitRegionBox}
            onCreateRegionBox={onCreateRegionBox}
            onPinIssueAt={(nx, ny) => onPinIssueAt(nx, ny)}
            onFocusIssue={onFocusIssue}
            onContextMenuAt={(clientX, clientY, normX, normY, region) => {
              const p = { clientX, clientY, normX, normY, region };
              setMenuPayload(p);
              menuRef.current?.openAt(p);
            }}
            onZoomChange={handleZoomReport}
          />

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
