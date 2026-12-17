import { useState } from 'react';
import { DEFAULT_READER_PREFS, parseReaderPrefs } from '@/lib/readerPrefs';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';

interface ReaderPrefsCardProps {
  settingsMap: Record<string, unknown>;
  onSetSetting: (key: string, value: unknown) => Promise<void>;
}

export function ReaderPrefsCard({ settingsMap, onSetSetting }: ReaderPrefsCardProps) {
  const { defaultDirection, mouseClickTurn, mouseWheelTurn } = parseReaderPrefs(settingsMap);
  const [resetOpen, setResetOpen] = useState(false);
  const defaults = DEFAULT_READER_PREFS;
  const changes = [
    ['reader.default_direction', defaultDirection, defaults.defaultDirection],
    ['reader.mouse_click_turn', mouseClickTurn, defaults.mouseClickTurn],
    ['reader.mouse_wheel_turn', mouseWheelTurn, defaults.mouseWheelTurn],
  ] as const;

  return (
    <Card className="space-y-4 p-5">
      <div>
        <h2 className="text-base font-semibold text-[var(--ink)]">阅读器默认偏好</h2>
        <p className="mt-1 text-xs text-[var(--ink-muted)]">
          新导入书籍及未单独记录阅读状态的书籍将使用以下默认方向；单本书可在阅读器顶部随时独立切换并按书记忆。
        </p>
      </div>

      <div className="max-w-sm">
        <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认翻页方向</label>
        <Select
          aria-label="默认翻页方向"
          className="mt-1.5 w-full"
          value={defaultDirection}
          onChange={(e) => void onSetSetting('reader.default_direction', e.target.value)}
        >
          <option value="ltr">左翻 (LTR，默认：向左上一页 / 向右下一页)</option>
          <option value="rtl">日漫右开 (RTL：向左下一页 / 向右上一页)</option>
          <option value="webtoon">条漫长卷（纵向瀑布流）</option>
        </Select>
      </div>

      <div className="space-y-2.5 border-t border-[var(--border)] pt-3 text-sm">
        <label className="flex items-start gap-3 cursor-pointer">
          <input
            className="mt-1"
            type="checkbox"
            aria-label="开启鼠标点击画面左右翻页"
            checked={mouseClickTurn}
            onChange={(e) => void onSetSetting('reader.mouse_click_turn', e.target.checked)}
          />
          <span>
            开启鼠标点击画面左右翻页
            <span className="mt-0.5 block text-xs text-[var(--ink-muted)]">
              单页 / 双页模式下点击画面左/右 35% 区域即可翻页（顺手打点模式下自动暂停点击翻页）。
            </span>
          </span>
        </label>
        <label className="flex items-start gap-3 cursor-pointer">
          <input
            className="mt-1"
            type="checkbox"
            aria-label="开启单页与双页滚轮翻页"
            checked={mouseWheelTurn}
            onChange={(e) => void onSetSetting('reader.mouse_wheel_turn', e.target.checked)}
          />
          <span>
            开启单页 / 双页滚轮翻页
            <span className="mt-0.5 block text-xs text-[var(--ink-muted)]">
              单页 / 双页模式到达画面顶部或底部时继续滚动滚轮自动翻页（支持鼠标侧键前进/后退翻页）。
            </span>
          </span>
        </label>
      </div>

      <Button
        variant="outline"
        size="sm"
        disabled={changes.every(([, value, target]) => value === target)}
        onClick={() => setResetOpen(true)}
      >
        恢复阅读器默认值
      </Button>
      <ConfirmDialog
        open={resetOpen}
        title="恢复阅读器默认值？"
        description="恢复为默认左翻 (LTR)，并开启鼠标点击翻页和滚轮翻页。不影响已单独记忆过的书籍。"
        confirmLabel="恢复"
        onCancel={() => setResetOpen(false)}
        onConfirm={() => {
          setResetOpen(false);
          for (const [key, value, target] of changes) {
            if (value !== target) void onSetSetting(key, target);
          }
        }}
      />
    </Card>
  );
}
