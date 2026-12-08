import { useCallback, useEffect, useRef, useState } from 'react';
import type { StyleDraft } from '@/components/workbench/RegionStyleFields';
import {
  DEFAULT_TYPESET_POLICY,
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
    tc: r.text_color || '#000000',
    sc: eff.strokeColor,
    sw: String(eff.strokeWidth),
    bg: r.bg_color ?? null,
  };
}

function buildPreviewRegion(
  base: RegionItem,
  tr: string,
  src: string,
  st: StyleDraft,
): RegionItem {
  const fs = st.fs.trim() ? Number(st.fs) : null;
  const lh = Number(st.lh) || 1.25;
  const ls = Number.isFinite(Number(st.ls)) ? Number(st.ls) : 0;
  const rot = Number.isFinite(Number(st.rot)) ? Number(st.rot) : 0;
  const sw = Math.max(0, Number(st.sw) || 0);
  const tc = st.tc || '#000000';
  const sc = sw > 0 ? st.sc : base.stroke_color;
  return {
    ...base,
    translated_text: tr,
    source_text: src,
    font_size: fs !== null && Number.isFinite(fs) ? fs : null,
    line_height: lh,
    letter_spacing: ls,
    rotation: rot,
    text_color: tc,
    stroke_color: sc,
    stroke_width: sw,
    bg_color: st.bg && st.bg.trim() ? st.bg : null,
    manual_edited: true,
  };
}

interface UseInspectorDraftOptions {
  region: RegionItem | null;
  typesetPolicy?: TypesetPolicy;
  onUpdateRegion: (next: RegionItem) => Promise<void> | void;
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

  const timerRef = useRef<number | null>(null);
  const dirtyRef = useRef(false);
  const pendingRef = useRef<RegionItem | null>(null);
  const lastIdRef = useRef<string | null>(null);
  const regionRef = useRef(region);
  const onUpdateRef = useRef(onUpdateRegion);
  const onPreviewRef = useRef(onLivePreviewChange);

  regionRef.current = region;
  onUpdateRef.current = onUpdateRegion;
  onPreviewRef.current = onLivePreviewChange;

  const clearTimer = () => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  };

  const flush = useCallback(async () => {
    clearTimer();
    const candidate = pendingRef.current;
    if (!dirtyRef.current || !candidate) {
      onPreviewRef.current(null);
      return;
    }
    dirtyRef.current = false;
    pendingRef.current = null;
    try {
      await onUpdateRef.current(candidate);
    } finally {
      if (!dirtyRef.current) onPreviewRef.current(null);
    }
  }, []);

  useEffect(() => {
    registerFlush?.(flush);
    return () => { registerFlush?.(null); };
  }, [flush, registerFlush]);

  useEffect(() => () => { void flush(); }, [flush]);

  useEffect(() => {
    const nextId = region?.id ?? null;
    if (lastIdRef.current !== nextId) {
      if (dirtyRef.current && pendingRef.current) {
        clearTimer();
        const stale = pendingRef.current;
        dirtyRef.current = false;
        pendingRef.current = null;
        void onUpdateRef.current(stale);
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
    const preview = buildPreviewRegion(cur, tr, src, st);
    dirtyRef.current = true;
    pendingRef.current = preview;
    onPreviewRef.current(preview);
    clearTimer();
    timerRef.current = window.setTimeout(() => {
      void flush();
    }, 400);
  }, [flush]);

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
  };
}
