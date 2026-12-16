import { GlossarySettings } from './GlossarySettings';
import { LlmCacheDirField } from './LlmCacheDirField';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { PipelineNumber } from '@/components/settings/PipelineNumber';

interface PipelineDefaultsCardProps {
  settingsMap: Record<string, unknown>;
  onSetSetting: (key: string, value: unknown) => Promise<void>;
  saveRevision?: number;
}

export function PipelineDefaultsCard({ settingsMap, onSetSetting, saveRevision = 0 }: PipelineDefaultsCardProps) {
  const inpaintStrategy = String(settingsMap['inpaint.strategy'] ?? 'lama');
  const defaultSfx = String(settingsMap['default.sfx_policy'] ?? 'skip');
  const timeoutSecs = Number(settingsMap['translation.timeout_secs'] ?? 120);
  const concurrency = Number(settingsMap['translation.concurrency'] ?? 2);
  const dilateOffset = Number(settingsMap['inpaint.mask_dilate_offset'] ?? 0);
  const detectorConf = Number(settingsMap['detector.conf_threshold'] ?? 0.28);
  const rawIdleSecs = settingsMap['vram.idle_auto_release_secs'];
  const idleAutoRelease = rawIdleSecs === undefined ? true : Number(rawIdleSecs) > 0;
  const idleReleaseSecs = Number(rawIdleSecs || 300);
  const autoUnloadOnBookDone = Boolean(settingsMap['vram.auto_unload_llm_on_book_done'] ?? false);
  const killLlmOnIdle = Boolean(settingsMap['vram.kill_llm_on_idle'] ?? false);
  const llmCacheDir = String(settingsMap['llm.cache_dir'] ?? '');
  const autoExtractGlossary = Boolean(settingsMap['glossary.auto_extract_on_book_run'] ?? true);

  return (
    <Card className="p-5">
      <div>
        <h2 className="text-base font-semibold text-[var(--ink)]">流水线默认策略与显存管理</h2>
        <p className="mt-1 text-xs text-[var(--ink-muted)]">检测、翻译和擦除偏好供后续任务使用。闲置释放策略在后台定期检查。</p>
      </div>

      <section className="mt-4">
        <h3 className="text-xs font-semibold text-[var(--ink-secondary)]">任务默认值</h3>
        <div className="mt-2 grid gap-4 md:grid-cols-2 xl:grid-cols-4">
          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">文字擦除方式</label>
            <Select aria-label="文字擦除方式" className="mt-1.5 w-full" value={inpaintStrategy} onChange={(event) => void onSetSetting('inpaint.strategy', event.target.value)}>
              <option value="lama">LaMa（默认，适用于全部文字）</option>
              <option value="auto">自动（均匀气泡区域尝试纯色填充）</option>
              <option value="solid_fill">纯色填充（手动选择）</option>
            </Select>
          </div>
          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">新导入书籍的拟声词默认策略</label>
            <Select aria-label="新导入书籍的拟声词默认策略" className="mt-1.5 w-full" value={defaultSfx} onChange={(event) => void onSetSetting('default.sfx_policy', event.target.value)}>
              <option value="skip">跳过拟声词</option>
              <option value="translate">识别并翻译拟声词</option>
            </Select>
            <p className="mt-1 text-[11px] text-[var(--ink-muted)]">只作为导入时的默认值，不会改变已有书籍设置。</p>
          </div>
          <PipelineNumber
            label="翻译请求超时"
            value={timeoutSecs}
            min={15}
            max={600}
            step={1}
            unit=" 秒"
            description="范围 15–600 秒。只影响后续翻译请求。"
            showSlider={false}
            saveRevision={saveRevision}
            onCommit={(value) => void onSetSetting('translation.timeout_secs', value)}
          />
          <PipelineNumber
            label="翻译并发页数"
            value={concurrency}
            min={1}
            max={8}
            step={1}
            unit=" 页"
            description="范围 1–8（默认 2）。1=顺序；2=本机 16GB 显存推荐；3–4=云端 API 推荐。"
            showSlider={false}
            saveRevision={saveRevision}
            onCommit={(value) => void onSetSetting('translation.concurrency', value)}
          />
        </div>
      </section>

      <section className="mt-4 border-t border-[var(--border)] pt-3">
        <h3 className="text-xs font-semibold text-[var(--ink-secondary)]">检测与擦除微调</h3>
        <div className="mt-3 grid gap-x-5 gap-y-4 md:grid-cols-2">
          <PipelineNumber
            label="擦除范围扩展"
            value={dilateOffset}
            min={-6}
            max={12}
            step={1}
            unit=" px"
            description="在按文字框尺寸计算的基础范围上增减像素。白边残留时可适当调大。"
            saveRevision={saveRevision}
            onCommit={(value) => void onSetSetting('inpaint.mask_dilate_offset', value)}
          />
          <PipelineNumber
            label="文字检测置信度阈值"
            value={detectorConf}
            min={0.15}
            max={0.65}
            step={0.01}
            unit=""
            description="默认 0.28。降低可增加弱对比文字召回，也可能增加误检。目前仅 RF-DETR 实现此设置，其他检测器使用 model.json 中的阈值。"
            saveRevision={saveRevision}
            onCommit={(value) => void onSetSetting('detector.conf_threshold', value)}
          />
        </div>
      </section>

      <section className="mt-4 space-y-3 border-t border-[var(--border)] pt-3">
        <h3 className="text-xs font-semibold text-[var(--ink-secondary)]">术语表与禁翻表</h3>
        <label className="flex cursor-pointer items-start gap-2 text-xs text-[var(--ink-secondary)]">
          <input className="mt-0.5" type="checkbox" checked={autoExtractGlossary} onChange={(event) => void onSetSetting('glossary.auto_extract_on_book_run', event.target.checked)} />
          <span>整卷运行时自动提取术语建议（推荐开启）<span className="mt-0.5 block text-[11px] text-[var(--ink-muted)]">本书词表为空且有至少 6 行 OCR 时，将文字样本发给翻译供应商；配合人名术语表可显著减少译名摇摆与拼音残留。错峰模式在翻译前留出 10 秒确认；普通模式完成后提供建议。关闭此项仍使用已确认术语。</span></span>
        </label>
        <GlossarySettings />
      </section>
      <section className="mt-4 space-y-3 border-t border-[var(--border)] pt-3">
        <h3 className="text-xs font-semibold">闲置释放与服务进程</h3>
        <div className="grid gap-3 md:grid-cols-2">
          <label className="flex cursor-pointer items-center gap-2 text-xs text-[var(--ink-secondary)]">
            <input type="checkbox" checked={idleAutoRelease} onChange={(event) => void onSetSetting('vram.idle_auto_release_secs', event.target.checked ? 300 : 0)} />
            闲置后释放视觉模型并尝试卸载本机翻译模型
          </label>
          {idleAutoRelease && (
            <PipelineNumber
              label="闲置时间"
              value={idleReleaseSecs}
              min={60}
              max={3600}
              step={1}
              unit=" 秒"
              description="允许 60–3600 秒，默认 300 秒，每 30 秒检查一次。"
              showSlider={false}
              saveRevision={saveRevision}
              onCommit={(value) => void onSetSetting('vram.idle_auto_release_secs', value)}
            />
          )}
        </div>
        <label className="flex cursor-pointer items-start gap-2 text-xs text-[var(--ink-secondary)]">
          <input className="mt-0.5" type="checkbox" checked={autoUnloadOnBookDone} onChange={(event) => void onSetSetting('vram.auto_unload_llm_on_book_done', event.target.checked)} />
          <span>整卷任务完成后立即释放模型<span className="mt-0.5 block text-[11px] text-[var(--ink-muted)]">释放应用内推理模型；使用本机翻译服务时也会尝试卸载对应模型，云端 API 不受影响。</span></span>
        </label>
        <label className={`flex items-start gap-2 text-xs text-[var(--ink-secondary)] ${idleAutoRelease ? 'cursor-pointer' : 'cursor-not-allowed opacity-50'}`}>
          <input className="mt-0.5" type="checkbox" aria-label="闲置释放时结束本软件启动的本机翻译服务" checked={idleAutoRelease && killLlmOnIdle} disabled={!idleAutoRelease} onChange={(event) => void onSetSetting('vram.kill_llm_on_idle', event.target.checked)} />
          <span>闲置释放时结束本软件启动的本机翻译服务<span className="mt-0.5 block text-[11px] text-[var(--ink-muted)]">{idleAutoRelease ? '独立于托盘。到时仅结束本软件拉起的服务，下次使用时重新启动。' : '请先开启上方的闲置释放并设置等待时间。'}</span></span>
        </label>
        <LlmCacheDirField
          value={llmCacheDir}
          saveRevision={saveRevision}
          onCommit={(value) => onSetSetting('llm.cache_dir', value)}
        />
      </section>
    </Card>
  );
}
