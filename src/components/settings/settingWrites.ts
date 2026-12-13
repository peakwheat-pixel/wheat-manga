import { api } from '@/lib/tauri';
import { queuePreference } from '@/lib/preferenceBarrier';

// 所有普通偏好写入都经过此入口。读取及恢复在共用 IPC 层等待同一队列。
export function savePreference(key: string, value: unknown) {
  return queuePreference(() => api.setSettingValue(key, value));
}

export function readPreferences() {
  return api.getSettingsMap();
}
