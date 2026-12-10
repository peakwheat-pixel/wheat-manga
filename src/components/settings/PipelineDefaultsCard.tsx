import { useEffect, useState } from 'react';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';

interface PipelineDefaultsCardProps {
  settingsMap: Record<string, unknown>;
  onSetSetting: (key: string, value: unknown) => Promise<void>;
}

export function PipelineDefaultsCard({ settingsMap, onSetSetting }: PipelineDefaultsCardProps) {
  const inpaintStrategy = String(settingsMap['inpaint.strategy'] ?? 'lama');
  const defaultSfx = String(settingsMap['default.sfx_policy'] ?? 'skip');
  const timeoutSecs = Number(settingsMap['translation.timeout_secs'] ?? 120);
  const dilateOffset = Number(settingsMap['inpaint.mask_dilate_offset'] ?? 0);
  const detectorConf = Number(settingsMap['detector.conf_threshold'] ?? 0.28);
  const rawIdleSecs = settingsMap['vram.idle_auto_release_secs'];
  const idleAutoRelease = rawIdleSecs === undefined ? true : Number(rawIdleSecs) > 0;
  const rawAutoUnload = settingsMap['vram.auto_unload_llm_on_book_done'];
  const autoUnloadOnBookDone = rawAutoUnload === undefined ? false : Boolean(rawAutoUnload);
  const rawKillOnIdle = settingsMap['vram.kill_llm_on_idle'];
  const killLlmOnIdle = rawKillOnIdle === undefined ? false : Boolean(rawKillOnIdle);
  const autoExtractGlossary = settingsMap['glossary.auto_extract_on_book_run'] === undefined ? true : Boolean(settingsMap['glossary.auto_extract_on_book_run']);

  const [dilateDraft, setDilateDraft] = useState(dilateOffset);
  const [confDraft, setConfDraft] = useState(detectorConf);
  useEffect(() => { setDilateDraft(dilateOffset); setConfDraft(detectorConf); }, [dilateOffset, detectorConf]);

  return (
    <Card className="p-5">
      <h2 className="text-base font-semibold text-[var(--ink)]">流水线默认策略与显存管理</h2>
      <div className="mt-3 grid gap-4 md:grid-cols-3">
        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">擦除策略（inpaint.strategy）</label>
          <Select className="mt-1.5 w-full" value={inpaintStrategy} onChange={(e) => onSetSetting('inpaint.strategy', e.target.value)}>
            <option value="lama">lama（默认：全走 Candle 动态 LaMa，防误遮）</option>
            <option value="auto">auto（自动：仅低方差气泡内走快填，其余走 LaMa）</option>
            <option value="solid_fill">solid_fill（纯色快填：仅手动显式开启）</option>
          </Select>
        </div>
        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认拟声词策略（sfx_policy）</label>
          <Select className="mt-1.5 w-full" value={defaultSfx} onChange={(e) => onSetSetting('default.sfx_policy', e.target.value)}>
            <option value="skip">SKIP（默认跳过跨画面拟声词）</option>
            <option value="translate">TRANSLATE（一并识别并翻译）</option>
          </Select>
        </div>
        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">翻译请求超时（秒）</label>
          <Select className="mt-1.5 w-full" value={String(timeoutSecs)} onChange={(e) => onSetSetting('translation.timeout_secs', Number(e.target.value))}>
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
          <p className="mt-1 text-[11px] text-[var(--ink-muted)]">默认 0.28 兼顾小字召回；调低抓更多弱对比文字，调高减少误检。仅对主力模型生效；备选检测器以它自己 model.json 里的阈值为准。</p>
        </div>
      </div>

      <div className="mt-3 space-y-2.5 border-t border-[var(--border)] pt-3">
        <div>
          <label className="flex items-center gap-2 text-xs font-medium text-[var(--ink-secondary)] cursor-pointer">
            <input type="checkbox" checked={autoExtractGlossary} onChange={(e) => void onSetSetting('glossary.auto_extract_on_book_run', e.target.checked)} />
            整卷翻译 / 错峰一键翻时自动提取术语表（当前卷为空时触发）
          </label>
          <p className="mt-0.5 text-[11px] text-[var(--ink-muted)]">自动采样整卷 OCR 对白并生成待确认专有名词建议，提取失败不阻断翻译流程。</p>
        </div>
        <label className="flex items-center gap-2 text-xs font-medium text-[var(--ink-secondary)] cursor-pointer">
          <input type="checkbox" checked={idleAutoRelease} onChange={(e) => void onSetSetting('vram.idle_auto_release_secs', e.target.checked ? 300 : 0)} />
          闲置 5 分钟自动释放显存
        </label>
        <label className="flex items-center gap-2 text-xs font-medium text-[var(--ink-secondary)] cursor-pointer">
          <input type="checkbox" checked={autoUnloadOnBookDone} onChange={(e) => void onSetSetting('vram.auto_unload_llm_on_book_done', e.target.checked)} />
          翻译完成后立即卸载模型（默认关闭，改由 5 分钟闲置或关闭窗口时自动卸载）
        </label>
        <label className="flex items-center gap-2 text-xs font-medium text-[var(--ink-secondary)] cursor-pointer">
          <input type="checkbox" checked={killLlmOnIdle} onChange={(e) => void onSetSetting('vram.kill_llm_on_idle', e.target.checked)} />
          闲置释放时连本机翻译服务进程一起结束
        </label>
        <p className="mt-0.5 text-[11px] text-[var(--ink-muted)]">
          默认关闭：闲置后只卸载模型，进程留着，下次翻译加载更快。开启后会结束由本软件拉起的服务进程（含子进程）；
          你自己手动启动的实例不会被结束。关闭软件时本软件拉起的进程总会结束。
        </p>
      </div>
    </Card>
  );
}
