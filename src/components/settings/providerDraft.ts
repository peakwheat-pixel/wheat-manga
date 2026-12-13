import { useCallback, useEffect, useRef, useState } from 'react';
import type { ProviderConfig } from '@/lib/types';

type ProbeStatus = { ok: boolean; text: string };

export function isLoopbackUrl(raw: string): boolean {
  try {
    const host = new URL(raw.trim()).hostname.toLowerCase();
    return host === '127.0.0.1' || host === 'localhost' || host === '::1' || host === '[::1]';
  } catch { return false; }
}

export function hasUnsavedProviderChanges(
  provider: ProviderConfig,
  draft: {
    url?: string; model?: string; key?: string; vlm?: boolean; thinking?: boolean; launch?: string;
  },
): boolean {
  return (draft.url !== undefined && draft.url.trim() !== provider.base_url)
    || (draft.model !== undefined && draft.model.trim() !== provider.model)
    || Boolean(draft.key?.trim())
    || (draft.vlm !== undefined && draft.vlm !== provider.vlm_enabled)
    || (draft.thinking !== undefined && draft.thinking !== provider.disable_thinking)
    || (draft.launch !== undefined && draft.launch.trim() !== (provider.launch_command ?? ''));
}

export function validateProviderDraft(
  input: { provider_id: string; name: string; base_url: string; model: string },
  existingIds: ReadonlySet<string>,
): string | null {
  const id = input.provider_id.trim();
  if (!/^[A-Za-z0-9_-]{1,64}$/.test(id)) return '标识需为 1–64 位字母、数字、短横线或下划线。';
  if (existingIds.has(id)) return '标识已存在，请改用新标识。';
  if (!input.name.trim()) return '请填写供应商显示名称。';
  if (!input.model.trim()) return '请填写模型名称。';
  const rawUrl = input.base_url.trim();
  if (rawUrl.includes('?') || rawUrl.includes('#') || rawUrl.includes('\\') || /[\u0000-\u001f\u007f]/.test(rawUrl)) {
    return '接口地址不能包含反斜线、控制字符、查询参数或片段。';
  }
  try {
    const url = new URL(rawUrl);
    if (!['http:', 'https:'].includes(url.protocol) || !url.hostname || url.username || url.password || url.search || url.hash) {
      return '接口地址需为不带账号、密码、查询参数或片段的 HTTP(S) 地址。';
    }
  } catch { return '请输入有效的 HTTP(S) 接口地址。'; }
  return null;
}

export function useProviderDrafts(providerIds: readonly string[]) {
  const [draftKeys, setDraftKeys] = useState<Record<string, string>>({});
  const [draftUrls, setDraftUrls] = useState<Record<string, string>>({});
  const [draftModels, setDraftModels] = useState<Record<string, string>>({});
  const [draftVlms, setDraftVlms] = useState<Record<string, boolean>>({});
  const [draftDisableThinkings, setDraftDisableThinkings] = useState<Record<string, boolean>>({});
  const [draftLaunchCommands, setDraftLaunchCommands] = useState<Record<string, string>>({});
  const [fetchedModels, setFetchedModels] = useState<Record<string, string[]>>({});
  const [probeStatus, setProbeStatus] = useState<Record<string, ProbeStatus>>({});
  const [busyProbePids, setBusyProbePids] = useState<Record<string, boolean>>({});
  const [busyModelsPids, setBusyModelsPids] = useState<Record<string, boolean>>({});
  const probeEpochs = useRef<Record<string, number>>({});
  const modelEpochs = useRef<Record<string, number>>({});

  const invalidateRequests = useCallback((id: string, clearModels: boolean) => {
    probeEpochs.current[id] = (probeEpochs.current[id] ?? 0) + 1;
    modelEpochs.current[id] = (modelEpochs.current[id] ?? 0) + 1;
    setProbeStatus((prev) => { const next = { ...prev }; delete next[id]; return next; });
    setBusyProbePids((prev) => { const next = { ...prev }; delete next[id]; return next; });
    setBusyModelsPids((prev) => { const next = { ...prev }; delete next[id]; return next; });
    if (clearModels) setFetchedModels((prev) => { const next = { ...prev }; delete next[id]; return next; });
  }, []);

  const clearDraft = useCallback((id: string) => {
    for (const set of [setDraftKeys, setDraftUrls, setDraftModels, setDraftLaunchCommands]) {
      set((prev) => { const next = { ...prev }; delete next[id]; return next; });
    }
    for (const set of [setDraftVlms, setDraftDisableThinkings]) {
      set((prev) => { const next = { ...prev }; delete next[id]; return next; });
    }
    invalidateRequests(id, true);
  }, [invalidateRequests]);

  const providerIdsKey = providerIds.join('\0');
  useEffect(() => {
    const ids = new Set(providerIdsKey ? providerIdsKey.split('\0') : []);
    const drafted = new Set([
      ...Object.keys(draftKeys), ...Object.keys(draftUrls), ...Object.keys(draftModels),
      ...Object.keys(draftVlms), ...Object.keys(draftDisableThinkings), ...Object.keys(draftLaunchCommands),
      ...Object.keys(fetchedModels), ...Object.keys(probeStatus), ...Object.keys(busyProbePids), ...Object.keys(busyModelsPids),
    ]);
    for (const id of drafted) if (!ids.has(id)) clearDraft(id);
  }, [providerIdsKey, draftKeys, draftUrls, draftModels, draftVlms, draftDisableThinkings, draftLaunchCommands, fetchedModels, probeStatus, busyProbePids, busyModelsPids, clearDraft]);

  const updateUrl = (id: string, url: string) => {
    setDraftUrls((prev) => ({ ...prev, [id]: url }));
    setDraftLaunchCommands((prev) => ({ ...prev, [id]: '' }));
    setDraftVlms((prev) => ({ ...prev, [id]: false }));
    setDraftDisableThinkings((prev) => ({ ...prev, [id]: isLoopbackUrl(url) }));
    setDraftKeys((prev) => ({ ...prev, [id]: '' }));
    invalidateRequests(id, true);
  };
  const updateModel = (id: string, model: string) => {
    setDraftModels((prev) => ({ ...prev, [id]: model }));
    invalidateRequests(id, false);
  };
  const updateKey = (id: string, key: string) => {
    setDraftKeys((prev) => ({ ...prev, [id]: key }));
    invalidateRequests(id, true);
  };
  const updateVlm = (id: string, enabled: boolean) => {
    setDraftVlms((prev) => ({ ...prev, [id]: enabled }));
    invalidateRequests(id, false);
  };
  const updateThinking = (id: string, enabled: boolean) => {
    setDraftDisableThinkings((prev) => ({ ...prev, [id]: enabled }));
    invalidateRequests(id, false);
  };
  const updateLaunch = (id: string, command: string) => setDraftLaunchCommands((prev) => ({ ...prev, [id]: command }));

  const beginProbe = (id: string) => {
    const epoch = (probeEpochs.current[id] ?? 0) + 1;
    probeEpochs.current[id] = epoch;
    setBusyProbePids((prev) => ({ ...prev, [id]: true }));
    return epoch;
  };
  const finishProbe = (id: string, epoch: number, result: ProbeStatus) => {
    if (probeEpochs.current[id] !== epoch) return false;
    setProbeStatus((prev) => ({ ...prev, [id]: result }));
    setBusyProbePids((prev) => { const next = { ...prev }; delete next[id]; return next; });
    return true;
  };
  const beginModelFetch = (id: string) => {
    const epoch = (modelEpochs.current[id] ?? 0) + 1;
    modelEpochs.current[id] = epoch;
    setBusyModelsPids((prev) => ({ ...prev, [id]: true }));
    return epoch;
  };
  const finishModelFetch = (id: string, epoch: number, models: string[]) => {
    if (modelEpochs.current[id] !== epoch) return false;
    setFetchedModels((prev) => ({ ...prev, [id]: models }));
    setBusyModelsPids((prev) => { const next = { ...prev }; delete next[id]; return next; });
    return true;
  };
  const failModelFetch = (id: string, epoch: number) => {
    if (modelEpochs.current[id] !== epoch) return false;
    setBusyModelsPids((prev) => { const next = { ...prev }; delete next[id]; return next; });
    return true;
  };

  return {
    draftKeys, draftUrls, draftModels, draftVlms, draftDisableThinkings, draftLaunchCommands,
    fetchedModels, probeStatus, busyProbePids, busyModelsPids, clearDraft,
    updateUrl, updateModel, updateKey, updateVlm, updateThinking, updateLaunch,
    beginProbe, finishProbe, beginModelFetch, finishModelFetch, failModelFetch,
  };
}
