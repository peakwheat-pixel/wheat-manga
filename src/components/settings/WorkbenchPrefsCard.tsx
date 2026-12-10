import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';

interface WorkbenchPrefsCardProps {
  settingsMap: Record<string, unknown>;
  onSetSetting: (key: string, value: unknown) => Promise<void>;
}

export function WorkbenchPrefsCard({ settingsMap, onSetSetting }: WorkbenchPrefsCardProps) {
  const viewMode = settingsMap['workbench.default_view_mode'] === 'raw' ? 'raw' : 'clean';
  const rawCmp = settingsMap['workbench.default_compare_mode'];
  const compareMode = rawCmp === 'side_by_side' || rawCmp === 'top_bottom' ? rawCmp : 'single';
  const showText = settingsMap['workbench.default_show_text'] === undefined ? true : Boolean(settingsMap['workbench.default_show_text']);
  const showBoxes = settingsMap['workbench.default_show_boxes'] === undefined ? true : Boolean(settingsMap['workbench.default_show_boxes']);
  const showIssues = settingsMap['workbench.default_show_issues'] === undefined ? true : Boolean(settingsMap['workbench.default_show_issues']);

  return (
    <Card className="p-5 space-y-3">
      <div>
        <h2 className="text-base font-semibold text-[var(--ink)]">工作台画布默认视图</h2>
        <p className="mt-1 text-xs text-[var(--ink-muted)]">
          控制进入工作台时的初始底图、对照方式与叠加层开关（在工作台切换时也会同步自动记忆）。
        </p>
      </div>

      <div className="grid gap-4 md:grid-cols-2">
        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认画布底图</label>
          <Select className="mt-1.5 w-full" value={viewMode} onChange={(e) => void onSetSetting('workbench.default_view_mode', e.target.value)}>
            <option value="clean">擦除图（默认，未擦除自动回退原图）</option>
            <option value="raw">原图</option>
          </Select>
        </div>

        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认对照模式</label>
          <Select className="mt-1.5 w-full" value={compareMode} onChange={(e) => void onSetSetting('workbench.default_compare_mode', e.target.value)}>
            <option value="single">单画布</option>
            <option value="side_by_side">左右对照（原图 / 译图同步缩放）</option>
            <option value="top_bottom">上下对照</option>
          </Select>
        </div>
      </div>

      <div className="flex flex-wrap gap-x-6 gap-y-2 border-t border-[var(--border)] pt-3 text-xs font-medium text-[var(--ink-secondary)]">
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={showText} onChange={(e) => void onSetSetting('workbench.default_show_text', e.target.checked)} />
          默认显示译文层
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={showBoxes} onChange={(e) => void onSetSetting('workbench.default_show_boxes', e.target.checked)} />
          默认显示气泡框
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={showIssues} onChange={(e) => void onSetSetting('workbench.default_show_issues', e.target.checked)} />
          默认显示问题打点
        </label>
      </div>
    </Card>
  );
}
