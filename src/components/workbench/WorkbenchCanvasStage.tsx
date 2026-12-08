import { Lock } from 'lucide-react';
import { BrushOverlaySvg } from '@/components/workbench/BrushOverlaySvg';
import { RESIZE_HANDLES } from '@/components/workbench/canvasGeometry';
import { PageTextCanvasLayer } from '@/components/workbench/PageTextCanvasLayer';
import { useCanvasStageDrag } from '@/components/workbench/useCanvasStageDrag';
import type { BrushStrokePoint, FontItem, IssueMarkerItem, RegionItem, WorkbenchToolMode } from '@/lib/types';
import { resolveEffectiveBoxPx, type TypesetPolicy } from '@/lib/typesetPolicy';
import { currentActivity } from '@/lib/workbenchActivity';
import { cn } from '@/lib/utils';

interface WorkbenchCanvasStageProps {
  viewportRef: React.RefObject<HTMLDivElement | null>;
  natW: number;
  natH: number;
  setNatSize: (size: { w: number; h: number }) => void;
  vp: { zoom: number; tx: number; ty: number };
  setVp: React.Dispatch<React.SetStateAction<{ zoom: number; tx: number; ty: number }>>;
  vpRef: React.RefObject<{ zoom: number; tx: number; ty: number }>;
  spaceDown: boolean;
  toNorm: (clientX: number, clientY: number) => [number, number];
  imageSrc: string;
  regions: RegionItem[];
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  typesetPolicy: TypesetPolicy;
  toolMode: WorkbenchToolMode;
  brushRadiusNorm: number;
  selectedRegionIds: string[];
  focusedIssueId: string | null;
  pageLocked: boolean;
  running: boolean;
  showText: boolean;
  showBoxes: boolean;
  showIssues: boolean;
  onSelectRegions: (ids: string[]) => void;
  onCommitRegionBox: (id: string, bbox: [number, number, number, number]) => void;
  onCreateRegionBox: (bbox: [number, number, number, number]) => void;
  onCommitBrushStroke: (points: BrushStrokePoint[], radiusNorm: number) => void;
  onPinIssueAt: (nx: number, ny: number) => void;
  onFocusIssue: (issue: IssueMarkerItem) => void;
  onContextMenuAt: (clientX: number, clientY: number, nx: number, ny: number, region: RegionItem | null) => void;
  onManualViewport?: () => void;
  onEditRegionText?: (region: RegionItem) => void;
}

export function WorkbenchCanvasStage(props: WorkbenchCanvasStageProps) {
  const {
    viewportRef, natW, natH, setNatSize, vp, setVp, vpRef, spaceDown, toNorm,
    imageSrc, regions, issues, fonts, typesetPolicy, toolMode, brushRadiusNorm,
    selectedRegionIds, focusedIssueId, pageLocked, running, showText,
    showBoxes, showIssues, onSelectRegions, onCommitRegionBox, onCreateRegionBox,
    onCommitBrushStroke, onPinIssueAt, onFocusIssue, onContextMenuAt, onManualViewport, onEditRegionText,
  } = props;

  const editDisabled = pageLocked || running;
  const isBrush = toolMode === 'restore_brush' || toolMode === 'inpaint_brush';
  const drag = useCanvasStageDrag({
    viewportRef, natW, natH, vp, setVp, vpRef, spaceDown, toNorm, regions, toolMode,
    brushRadiusNorm, selectedRegionIds, editDisabled, isBrush, onSelectRegions,
    onCommitRegionBox, onCreateRegionBox, onCommitBrushStroke, onPinIssueAt, onManualViewport,
  });

  const brushRadiusPx = Math.max(2, brushRadiusNorm * Math.max(natW, natH));
  const cursorClass = spaceDown
    ? 'cursor-grab'
    : isBrush && !editDisabled
      ? 'cursor-none'
      : toolMode === 'draw' || toolMode === 'issue'
        ? 'cursor-crosshair'
        : 'cursor-default';

  return (
    <div
      ref={viewportRef}
      onPointerDownCapture={(ev) => {
        const field = document.activeElement;
        if (field instanceof HTMLElement && field.matches('textarea, input, select')) field.blur();
        if (currentActivity() === 'saving') ev.stopPropagation();
      }}
      onPointerDown={(ev) => {
        if (currentActivity() === 'saving') return;
        drag.onStagePointerDown(ev);
      }}
      onPointerMove={drag.onStagePointerMove}
      onPointerUp={drag.onStagePointerUp}
      onPointerCancel={drag.onStagePointerUp}
      onPointerLeave={() => drag.setHoverNorm(null)}
      onContextMenu={(ev) => {
        ev.preventDefault();
        const [nx, ny] = toNorm(ev.clientX, ev.clientY);
        const hit = regions.find((r) => nx >= r.bbox_x && nx <= r.bbox_x + r.bbox_w && ny >= r.bbox_y && ny <= r.bbox_y + r.bbox_h) ?? null;
        if (hit && !selectedRegionIds.includes(hit.id)) onSelectRegions([hit.id]);
        onContextMenuAt(ev.clientX, ev.clientY, nx, ny, hit);
      }}
      className={cn('relative min-h-0 flex-1 overflow-hidden rounded-lg bg-slate-900/10 select-none touch-none', cursorClass)}
    >
      <div
        style={{ width: natW, height: natH, transform: `translate3d(${vp.tx}px, ${vp.ty}px, 0) scale(${vp.zoom})`, transformOrigin: '0 0', willChange: 'transform' }}
        className="relative shadow-lg"
      >
        <img
          src={imageSrc}
          alt="工作台页面"
          draggable={false}
          onLoad={(e) => {
            const img = e.currentTarget;
            if (img.naturalWidth > 0 && img.naturalHeight > 0 && (img.naturalWidth !== natW || img.naturalHeight !== natH)) {
              setNatSize({ w: img.naturalWidth, h: img.naturalHeight });
            }
          }}
          className="block h-full w-full pointer-events-none"
        />
        <PageTextCanvasLayer regions={drag.effectiveRegions} pageW={natW} pageH={natH} fonts={fonts} visible={showText} typesetPolicy={typesetPolicy} />
        {showBoxes && regions.map((r, idx) => {
          const isDragging = drag.draftBox?.id === r.id;
          const eff = !isDragging && !r.region_locked && typesetPolicy.boxPaddingPx
            ? resolveEffectiveBoxPx(r, natW, natH, typesetPolicy)
            : null;
          const box = isDragging
            ? drag.draftBox!.box
            : eff
              ? [eff.bx / natW, eff.by / natH, eff.bw / natW, eff.bh / natH]
              : [r.bbox_x, r.bbox_y, r.bbox_w, r.bbox_h];
          const sel = selectedRegionIds.includes(r.id);
          return (
            <div
              key={r.id}
              onPointerDown={(e) => drag.startRegionDrag(e, r)}
              onDoubleClick={(e) => {
                if (isBrush || toolMode !== 'select') return;
                e.stopPropagation();
                onSelectRegions([r.id]);
                onEditRegionText?.(r);
              }}
              style={{ left: `${box[0] * 100}%`, top: `${box[1] * 100}%`, width: `${box[2] * 100}%`, height: `${box[3] * 100}%` }}
              className={cn(
                'absolute border-2 transition-colors',
                sel ? 'border-amber-500 bg-amber-400/15 z-10' : 'border-blue-500/75 bg-blue-500/10 hover:border-blue-400',
                isBrush ? 'pointer-events-none' : (!editDisabled && !r.region_locked && toolMode === 'select' ? 'cursor-move' : 'cursor-pointer'),
              )}
            >
              <span
                className={cn(
                  'pointer-events-none absolute inline-flex items-center gap-0.5 px-1 text-[10px] leading-4 font-bold text-white shadow-xs',
                  box[1] >= 0.025 ? '-top-4 -left-[2px] rounded-t' : 'top-0 left-0 rounded-br',
                  sel ? 'bg-amber-500' : 'bg-blue-600/90',
                )}
              >
                #{idx + 1}
                {(r.translation_locked || r.inpaint_locked || r.region_locked) && <Lock className="h-2.5 w-2.5" />}
              </span>
              {sel && selectedRegionIds.length === 1 && !editDisabled && !r.region_locked && toolMode === 'select' &&
                RESIZE_HANDLES.map((h) => (
                  <span key={h.dir} onPointerDown={(e) => drag.startRegionDrag(e, r, h.dir)} style={{ cursor: h.cursor }} className={cn('absolute h-2.5 w-2.5 rounded-xs border border-white bg-amber-500 shadow', h.cls)} />
                ))}
            </div>
          );
        })}
        {drag.drawBox && (
          <div style={{ left: `${drag.drawBox[0] * 100}%`, top: `${drag.drawBox[1] * 100}%`, width: `${drag.drawBox[2] * 100}%`, height: `${drag.drawBox[3] * 100}%` }} className="pointer-events-none absolute border-2 border-dashed border-emerald-500 bg-emerald-400/15" />
        )}
        <BrushOverlaySvg
          natW={natW}
          natH={natH}
          zoom={vp.zoom}
          brushRadiusPx={brushRadiusPx}
          brushStroke={drag.brushStroke}
          hoverNorm={drag.hoverNorm}
          showCursor={isBrush && !editDisabled}
          variant={toolMode === 'inpaint_brush' ? 'inpaint' : 'restore'}
        />
        {showIssues && issues.filter((m) => m.pos_x !== null && m.pos_y !== null).map((m, i) => (
          <button
            key={m.id}
            type="button"
            title={m.note || m.kind}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => { e.stopPropagation(); onFocusIssue(m); }}
            style={{ left: `${(m.pos_x ?? 0) * 100}%`, top: `${(m.pos_y ?? 0) * 100}%` }}
            className={cn(
              'absolute -translate-x-1/2 -translate-y-1/2 flex h-6 w-6 items-center justify-center rounded-full border-2 border-white text-[11px] font-bold text-white shadow cursor-pointer',
              m.state === 'resolved' ? 'bg-emerald-600' : 'bg-rose-600',
              focusedIssueId === m.id && 'ring-4 ring-amber-400 scale-110',
            )}
          >
            {i + 1}
          </button>
        ))}
      </div>
    </div>
  );
}
