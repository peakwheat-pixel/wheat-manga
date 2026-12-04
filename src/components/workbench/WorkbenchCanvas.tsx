import { FolderSearch } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { PageItem, RegionItem } from '@/lib/types';

interface WorkbenchCanvasProps {
  activePage: PageItem | null;
  regions: RegionItem[];
  viewMode: 'raw' | 'clean';
  running: boolean;
  onViewModeChange: (mode: 'raw' | 'clean') => void;
  onRevealSource: (pageId: string) => void;
  onReInpaintMissingPage: (pageId: string) => void;
}

export function WorkbenchCanvas({
  activePage,
  regions,
  viewMode,
  running,
  onViewModeChange,
  onRevealSource,
  onReInpaintMissingPage,
}: WorkbenchCanvasProps) {
  const imageSrc = activePage
    ? viewMode === 'clean'
      ? nmPageCleanUrl(activePage.id, activePage.updated_at)
      : nmPageRawUrl(activePage.id)
    : '';

  return (
    <Card className="flex flex-col overflow-hidden p-3">
      {activePage && (
        <>
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-1.5">
              <Button size="sm" variant={viewMode === 'clean' ? 'primary' : 'outline'} onClick={() => onViewModeChange('clean')}>
                擦除底图
              </Button>
              <Button size="sm" variant={viewMode === 'raw' ? 'primary' : 'outline'} onClick={() => onViewModeChange('raw')}>
                原图
              </Button>
              <Badge tone="accent">译:{activePage.translate_status}</Badge>
              <Badge tone="success">擦:{activePage.inpaint_status}</Badge>
            </div>
            <Button size="sm" variant="ghost" onClick={() => onRevealSource(activePage.id)}>
              <FolderSearch className="h-3.5 w-3.5" />
              定位原图
            </Button>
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
          <div className="flex flex-1 items-center justify-center overflow-auto rounded-lg bg-slate-950/5 p-2">
            <div className="relative inline-block max-h-full max-w-full">
              <img src={imageSrc} alt={`第 ${activePage.page_index + 1} 页`} className="max-h-[68vh] max-w-full object-contain" />
              {regions.map((r, i) => (
                <div
                  key={r.id}
                  style={{
                    left: `${r.bbox_x * 100}%`,
                    top: `${r.bbox_y * 100}%`,
                    width: `${r.bbox_w * 100}%`,
                    height: `${r.bbox_h * 100}%`,
                  }}
                  className="pointer-events-none absolute border border-blue-500/80 bg-blue-500/10"
                >
                  <span className="bg-blue-600 px-1 text-[10px] font-bold text-white">#{i + 1}</span>
                </div>
              ))}
            </div>
          </div>
        </>
      )}
    </Card>
  );
}
