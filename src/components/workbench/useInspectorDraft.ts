import { useCallback, useEffect, useRef, useState } from 'react';
import type { StyleDraft } from '@/components/workbench/RegionStyleFields';
import { buildPreviewRegion, clampStyleDraft } from '@/components/workbench/numericInput';
import { createDraftScheduler, type DraftScheduler } from '@/components/workbench/draftScheduler';
import type { RegionUpdate } from '@/components/workbench/regionPatch';
import {
  DEFAULT_TYPESET_POLICY,
  firstEditStyle, resolveEffectiveTextColor,
  resolveEffectiveRegionDraftDefaults,
  type TypesetPolicy,
} from '@/lib/typesetPolicy';
import type { RegionItem } from '@/lib/types';

function toStyleDraft(r: RegionItem | null, policy: TypesetPolicy = DEFAULT_TYPESET_POLICY): StyleDraft {
  if (!r) {
    return {
      fs: '',
      lh: String(policy.defaultLineHeight),
      ls: '0',
      rot: '0',
      tc: '#000000',
      sc: policy.defaultStrokeColor || '#ffffff',
      sw: String(policy.defaultStrokeEnabled ? policy.defaultStrokeWidth : 0),
      bg: null,
    };
  }
  const eff = resolveEffectiveRegionDraftDefaults(r, policy);
  return {
    fs: eff.fontSize != null ? String(eff.fontSize) : '',
    lh: String(eff.lineHeight),
    ls: String(r.letter_spacing ?? 0),
    rot: String(r.rotation ?? 0),
    tc: resolveEffectiveTextColor(r, policy),
    sc: eff.strokeColor,
    sw: String(eff.strokeWidth),
    bg: r.bg_color ?? null,
  };
}

interface UseInspectorDraftOptions {
  region: RegionItem | null;
  typesetPolicy?: TypesetPolicy;
  onUpdateRegion: RegionUpdate;
  onLivePreviewChange: (region: RegionItem | null) => void;
  registerFlush?: (fn: (() => Promise<void>) | null) => void;
}

/** 精修属性实时草稿：即时驱动画布预览，400ms 防抖写入，切框/切页/失焦自动 flush */
export function useInspectorDraft({
  region,
  typesetPolicy = DEFAULT_TYPESET_POLICY,
  onUpdateRegion,
  onLivePreviewChange,
  registerFlush,
}: UseInspectorDraftOptions) {
  const [draftTr, setDraftTr] = useState('');
  const [draftSrc, setDraftSrc] = useState('');
  const [draftStyle, setDraftStyle] = useState<StyleDraft>(() => toStyleDraft(null, typesetPolicy));

  const dirtyRef = useRef(false);
  const pendingRef = useRef<Parameters<RegionUpdate> | null>(null);
  const lastIdRef = useRef<string | null>(null);
  const regionRef = useRef(region);
  const onUpdateRef = useRef(onUpdateRegion);
  const onPreviewRef = useRef(onLivePreviewChange);
  // 防抖保存的计时：输入法组合进行中不计时，否则拼音串会被当成译文写进去
  const schedulerRef = useRef<DraftScheduler | null>(null);

  regionRef.current = region;
  onUpdateRef.current = onUpdateRegion;
  onPreviewRef.current = onLivePreviewChange;

  const flush = useCallback(async () => {
    schedulerRef.current?.cancel();
    // 输入法还在组合：此刻提交落库的是拼音串，等组合结束后由调度器重新提交
    if (schedulerRef.current?.composing) return;
    const candidate = pendingRef.current;
    if (!dirtyRef.current || !candidate) {
      onPreviewRef.current(null);
      return;
    }
    dirtyRef.current = false;
    pendingRef.current = null;
    try {
      await onUpdateRef.current(...candidate);
      // 越界的数值已按后端值域保存，输入框同步回写成同一个值
      setDraftStyle((s) => clampStyleDraft(s));
    } finally {
      if (!dirtyRef.current) onPreviewRef.current(null);
    }
  }, []);

  if (schedulerRef.current === null) schedulerRef.current = createDraftScheduler(() => { void flush(); });
  const scheduler = schedulerRef.current;

  useEffect(() => {
    registerFlush?.(flush);
    return () => { registerFlush?.(null); };
  }, [flush, registerFlush]);

  useEffect(() => () => { void flush(); }, [flush]);

  useEffect(() => {
    const nextId = region?.id ?? null;
    if (lastIdRef.current !== nextId) {
      if (dirtyRef.current && pendingRef.current) {
        scheduler.cancel();
        const stale = pendingRef.current;
        dirtyRef.current = false;
        pendingRef.current = null;
        // 组合还没结束就被切走：这份草稿是拼音串，不能落库
        if (!scheduler.composing) void onUpdateRef.current(...stale);
        scheduler.compositionEnd();
      }
      onPreviewRef.current(null);
      lastIdRef.current = nextId;
      setDraftTr(region?.translated_text ?? '');
      setDraftSrc(region?.source_text ?? '');
      setDraftStyle(toStyleDraft(region, typesetPolicy));
      return;
    }
    if (!dirtyRef.current) {
      setDraftTr(region?.translated_text ?? '');
      setDraftSrc(region?.source_text ?? '');
      setDraftStyle(toStyleDraft(region, typesetPolicy));
    }
  }, [region?.id, region?.updated_at, region?.translated_text, region?.source_text, region?.manual_edited, typesetPolicy]);

  const scheduleUpdate = useCallback((tr: string, src: string, st: StyleDraft) => {
    const cur = regionRef.current;
    if (!cur) return;
    const apply = (base: RegionItem) => buildPreviewRegion({ ...base, ...firstEditStyle(base, typesetPolicy) }, tr, src, st);
    const preview = apply(cur);
    dirtyRef.current = true;
    pendingRef.current = [preview, apply];
    onPreviewRef.current(preview);
    scheduler.schedule();
  }, [typesetPolicy, scheduler]);

  const updateTranslation = (val: string) => {
    setDraftTr(val);
    scheduleUpdate(val, draftSrc, draftStyle);
  };

  const updateSource = (val: string) => {
    setDraftSrc(val);
    scheduleUpdate(draftTr, val, draftStyle);
  };

  const updateStyle = (updater: StyleDraft | ((prev: StyleDraft) => StyleDraft)) => {
    const next = typeof updater === 'function' ? updater(draftStyle) : updater;
    setDraftStyle(next);
    scheduleUpdate(draftTr, draftSrc, next);
  };

  return {
    draftTr,
    draftSrc,
    draftStyle,
    updateTranslation,
    updateSource,
    updateStyle,
    flush,
    compositionStart: scheduler.compositionStart,
    compositionEnd: scheduler.compositionEnd,
  };
}
