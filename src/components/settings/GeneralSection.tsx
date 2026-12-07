import { useEffect, useState } from 'react';
import { FolderOpen } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Input, Select } from '@/components/ui/Input';
import { BUILTIN_SYSTEM_FAMILIES, customFontCssFamily, systemFontCssFamily } from '@/lib/fontLoader';
import type { FontItem } from '@/lib/types';

interface GeneralSectionProps {
  settingsMap: Record<string, unknown>;
  fontsDir: string;
  fonts: FontItem[];
  onSetSetting: (key: string, value: unknown) => Promise<void>;
  onOpenFontsDir: () => void;
}

export function GeneralSection({
  settingsMap,
  fontsDir,
  fonts,
  onSetSetting,
  onOpenFontsDir,
}: GeneralSectionProps) {
  const [showSystemFonts, setShowSystemFonts] = useState(false);
  const inpaintStrategy = String(settingsMap['inpaint.strategy'] ?? 'lama');
  const defaultSfx = String(settingsMap['default.sfx_policy'] ?? 'skip');
  const timeoutSecs = Number(settingsMap['translation.timeout_secs'] ?? 120);
  const dilateOffset = Number(settingsMap['inpaint.mask_dilate_offset'] ?? 0);
  const detectorConf = Number(settingsMap['detector.conf_threshold'] ?? 0.28);
  const rawIdleSecs = settingsMap['vram.idle_auto_release_secs'];
  const idleAutoRelease = rawIdleSecs === undefined ? true : Number(rawIdleSecs) > 0;
  const rawAutoUnload = settingsMap['vram.auto_unload_llm_on_book_done'];
  const autoUnloadOnBookDone = rawAutoUnload === undefined ? true : Boolean(rawAutoUnload);

  const defaultFontFamily = String(settingsMap['typeset.default_font_family'] ?? '');
  const defaultLineHeight = String(settingsMap['typeset.default_line_height'] ?? '1.25');
  const defaultStrokeWidth = String(settingsMap['typeset.default_stroke_width'] ?? '0');
  const defaultStrokeColor = String(settingsMap['typeset.default_stroke_color'] ?? '#ffffff');
  const defaultTextAlign = String(settingsMap['typeset.default_text_align'] ?? 'center');

  const [dilateDraft, setDilateDraft] = useState(dilateOffset);
  const [confDraft, setConfDraft] = useState(detectorConf);
  const [lhDraft, setLhDraft] = useState(defaultLineHeight);
  const [swDraft, setSwDraft] = useState(defaultStrokeWidth);
  const [scDraft, setScDraft] = useState(defaultStrokeColor);

  useEffect(() => { setDilateDraft(dilateOffset); setConfDraft(detectorConf); }, [dilateOffset, detectorConf]);
  useEffect(() => { setLhDraft(defaultLineHeight); setSwDraft(defaultStrokeWidth); setScDraft(defaultStrokeColor); }, [defaultLineHeight, defaultStrokeWidth, defaultStrokeColor]);

  const customFonts = fonts.filter((f) => f.source === 'custom');
  const systemFonts = fonts.filter((f) => f.source === 'system');

  return (
    <div className="space-y-4">
      <Card className="p-5">
        <h2 className="text-base font-semibold text-[var(--ink)]">流水线默认策略</h2>
        <div className="mt-3 grid gap-4 md:grid-cols-3">
          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">
              擦除策略（inpaint.strategy）
            </label>
            <Select
              className="mt-1.5 w-full"
              value={inpaintStrategy}
              onChange={(e) => onSetSetting('inpaint.strategy', e.target.value)}
            >
              <option value="lama">lama（默认：全走 Candle 动态 LaMa，防误遮）</option>
              <option value="auto">auto（自动：仅低方差气泡内走快填，其余走 LaMa）</option>
              <option value="solid_fill">solid_fill（纯色快填：仅手动显式开启）</option>
            </Select>
          </div>

          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">
              默认拟声词策略（sfx_policy）
            </label>
            <Select
              className="mt-1.5 w-full"
              value={defaultSfx}
              onChange={(e) => onSetSetting('default.sfx_policy', e.target.value)}
            >
              <option value="skip">SKIP（默认跳过跨画面拟声词）</option>
              <option value="translate">TRANSLATE（一并识别并翻译）</option>
            </Select>
          </div>

          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">
              翻译请求超时（秒）
            </label>
            <Select
              className="mt-1.5 w-full"
              value={String(timeoutSecs)}
              onChange={(e) => onSetSetting('translation.timeout_secs', Number(e.target.value))}
            >
              <option value="60">60 秒（快响应云端 API）</option>
              <option value="120">120 秒（默认，本地模型冷启动推荐）</option>
              <option value="240">240 秒（大模型/长上下文）</option>
              <option value="300">300 秒</option>
              <option value="600">600 秒</option>
            </Select>
          </div>
        </div>
        <div className="mt-4 grid gap-4 border-t border-[var(--border)] pt-3 md:grid-cols-2">
          <div>
            <div className="flex items-center justify-between text-xs font-medium text-[var(--ink-secondary)]">
              <span>擦除掩膜膨胀微调（inpaint.mask_dilate_offset）</span>
              <span className="font-mono text-[var(--ink)]">{dilateDraft >= 0 ? `+${dilateDraft}` : dilateDraft} px</span>
            </div>
            <input type="range" min={-6} max={12} step={1} value={dilateDraft} onChange={(e) => setDilateDraft(Number(e.target.value))} onPointerUp={() => dilateDraft !== dilateOffset && void onSetSetting('inpaint.mask_dilate_offset', dilateDraft)} onBlur={() => dilateDraft !== dilateOffset && void onSetSetting('inpaint.mask_dilate_offset', dilateDraft)} onKeyUp={() => dilateDraft !== dilateOffset && void onSetSetting('inpaint.mask_dilate_offset', dilateDraft)} className="mt-2 h-1.5 w-full cursor-pointer accent-[var(--accent)]" />
            <p className="mt-1 text-[11px] text-[var(--ink-muted)]">在短边自适应半径基础上增减像素；残留白边可调大。</p>
          </div>
          <div>
            <div className="flex items-center justify-between text-xs font-medium text-[var(--ink-secondary)]">
              <span>文字检测置信度阈值（detector.conf_threshold）</span>
              <span className="font-mono text-[var(--ink)]">{confDraft.toFixed(2)}</span>
            </div>
            <input type="range" min={0.15} max={0.65} step={0.01} value={confDraft} onChange={(e) => setConfDraft(Number(e.target.value))} onPointerUp={() => Math.abs(confDraft - detectorConf) > 1e-4 && void onSetSetting('detector.conf_threshold', Number(confDraft.toFixed(2)))} onBlur={() => Math.abs(confDraft - detectorConf) > 1e-4 && void onSetSetting('detector.conf_threshold', Number(confDraft.toFixed(2)))} onKeyUp={() => Math.abs(confDraft - detectorConf) > 1e-4 && void onSetSetting('detector.conf_threshold', Number(confDraft.toFixed(2)))} className="mt-2 h-1.5 w-full cursor-pointer accent-[var(--accent)]" />
            <p className="mt-1 text-[11px] text-[var(--ink-muted)]">默认 0.28 兼顾小字召回；调低抓更多弱对比文字，调高减少误检。</p>
          </div>
        </div>
        <div className="mt-3 space-y-2.5 border-t border-[var(--border)] pt-3">
          <div>
            <label className="flex items-center gap-2 text-xs font-medium text-[var(--ink-secondary)] cursor-pointer">
              <input type="checkbox" checked={idleAutoRelease} onChange={(e) => void onSetSetting('vram.idle_auto_release_secs', e.target.checked ? 300 : 0)} />
              闲置 5 分钟自动释放显存
            </label>
            <p className="mt-0.5 text-[11px] text-[var(--ink-muted)]">连续 5 分钟无视觉或本地大模型推理后自动释放显存、内存并卸载回环模型。</p>
          </div>
          <div>
            <label className="flex items-center gap-2 text-xs font-medium text-[var(--ink-secondary)] cursor-pointer">
              <input type="checkbox" checked={autoUnloadOnBookDone} onChange={(e) => void onSetSetting('vram.auto_unload_llm_on_book_done', e.target.checked)} />
              整卷翻译完成后自动卸载本地大模型
            </label>
            <p className="mt-0.5 text-[11px] text-[var(--ink-muted)]">整卷或错峰批量翻译结束后，自动通知本机 Basalt / Ollama 卸载大模型以释放显存与内存（单页精修仍保留热缓存）。</p>
          </div>
        </div>
      </Card>

      <Card className="p-5">
        <div>
          <h2 className="text-base font-semibold text-[var(--ink)]">默认排版样式</h2>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">
            应用于工作台手动新建气泡与流水线新识别气泡的初始默认样式（不影响已精修气泡）。
          </p>
        </div>
        <div className="mt-3 grid gap-4 md:grid-cols-5">
          <div className="md:col-span-2">
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认字体</label>
            <Select className="mt-1.5 w-full" value={defaultFontFamily} onChange={(e) => void onSetSetting('typeset.default_font_family', e.target.value)}>
              <option value="">默认黑体回退</option>
              {customFonts.length > 0 && (
                <optgroup label="外置自定义字体 (fonts/)">
                  {customFonts.map((f) => (
                    <option key={f.filename} value={customFontCssFamily(f)}>{f.name} ({f.format})</option>
                  ))}
                </optgroup>
              )}
              <optgroup label="常用中文字体">
                {BUILTIN_SYSTEM_FAMILIES.map((fam) => (
                  <option key={fam} value={fam}>{fam}</option>
                ))}
              </optgroup>
              {systemFonts.length > 0 && (
                <optgroup label="系统字体">
                  {systemFonts.map((f) => (
                    <option key={f.filename} value={systemFontCssFamily(f)}>{f.name}</option>
                  ))}
                </optgroup>
              )}
            </Select>
          </div>

          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认对齐</label>
            <Select className="mt-1.5 w-full" value={defaultTextAlign} onChange={(e) => void onSetSetting('typeset.default_text_align', e.target.value)}>
              <option value="start">靠前对齐</option>
              <option value="center">居中对齐</option>
              <option value="end">靠后对齐</option>
            </Select>
          </div>

          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认行高</label>
            <Input
              className="mt-1.5"
              type="number"
              step={0.05}
              min={0.8}
              max={2.5}
              value={lhDraft}
              onChange={(e) => setLhDraft(e.target.value)}
              onBlur={() => {
                const n = Number(lhDraft);
                const clamped = Number.isFinite(n) ? Math.min(2.5, Math.max(0.8, n)) : 1.25;
                setLhDraft(String(clamped));
                if (String(clamped) !== defaultLineHeight) {
                  void onSetSetting('typeset.default_line_height', clamped);
                }
              }}
            />
          </div>

          <div className="grid grid-cols-2 gap-2">
            <div>
              <label className="block text-xs font-medium text-[var(--ink-secondary)]">描边宽</label>
              <Input
                className="mt-1.5"
                type="number"
                step={0.5}
                min={0}
                max={10}
                value={swDraft}
                onChange={(e) => setSwDraft(e.target.value)}
                onBlur={() => {
                  const n = Number(swDraft);
                  const clamped = Number.isFinite(n) ? Math.min(10, Math.max(0, n)) : 0;
                  setSwDraft(String(clamped));
                  if (String(clamped) !== defaultStrokeWidth) {
                    void onSetSetting('typeset.default_stroke_width', clamped);
                  }
                }}
              />
            </div>
            <div>
              <label className="block text-xs font-medium text-[var(--ink-secondary)]">描边色</label>
              <input
                type="color"
                value={scDraft}
                onChange={(e) => setScDraft(e.target.value)}
                onBlur={() => {
                  if (scDraft !== defaultStrokeColor) {
                    void onSetSetting('typeset.default_stroke_color', scDraft);
                  }
                }}
                className="mt-1.5 h-9 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"
              />
            </div>
          </div>
        </div>
      </Card>

      <Card className="p-5">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-[var(--ink)]">
              字体管理（外置 fonts/ + 系统字体）
            </h2>
            <p className="mt-1 text-xs text-[var(--ink-muted)] break-all">{fontsDir}</p>
          </div>
          <div className="flex gap-2">
            <Button size="sm" variant="secondary" onClick={() => setShowSystemFonts((v) => !v)}>
              {showSystemFonts ? '收起系统字体' : `查看系统字体 (${systemFonts.length})`}
            </Button>
            <Button size="sm" variant="outline" onClick={onOpenFontsDir}>
              <FolderOpen className="h-3.5 w-3.5" />
              打开字体目录
            </Button>
          </div>
        </div>

        <div className="mt-3 flex flex-wrap gap-2">
          {customFonts.length === 0 ? (
            <span className="text-xs text-[var(--ink-muted)]">
              外置 fonts/ 暂无自定义字体（已扫描到 {systemFonts.length} 个系统字体）。
            </span>
          ) : (
            customFonts.map((f) => (
              <Badge key={f.path} tone="accent">
                {f.name} ({f.format})
              </Badge>
            ))
          )}
        </div>

        {showSystemFonts && systemFonts.length > 0 && (
          <div className="mt-3 flex max-h-36 flex-wrap gap-1.5 overflow-y-auto border-t border-[var(--border)] pt-3">
            {systemFonts.slice(0, 80).map((f) => (
              <Badge key={f.path} tone="neutral">
                {f.name}
              </Badge>
            ))}
            {systemFonts.length > 80 && (
              <span className="text-xs text-[var(--ink-muted)]">
                仅预览前 80 项，共 {systemFonts.length} 个系统字体
              </span>
            )}
          </div>
        )}
      </Card>
    </div>
  );
}
