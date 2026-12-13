import { expect, it, vi } from 'vitest';
import { api } from '@/lib/tauri';
import { savePreference } from '@/components/settings/settingWrites';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

function gate() {
  let open!: () => void;
  const done = new Promise<void>((resolve) => { open = resolve; });
  return { done, open };
}

it('跨页进入阅读器、导出和创建备份时，直接 IPC 读取也等待两次修改', async () => {
  const first = gate();
  const store: Record<string, unknown> = {};
  invoke.mockReset().mockImplementation(async (cmd, args) => {
    if (cmd === 'set_setting_value') {
      if (args.key === 'typeset.default_font_size') await first.done;
      store[args.key] = args.value;
    }
    return { ...store };
  });
  const a = savePreference('typeset.default_font_size', 42);
  const b = savePreference('typeset.auto_font_size', false);
  const reads = [api.getSettingsMap(), api.getSettingsMap(), api.createBackup(false)];
  await Promise.resolve();
  expect(invoke).toHaveBeenCalledTimes(1);
  first.open();
  await Promise.all([a, b]);
  for (const read of reads) expect(await read).toEqual({ 'typeset.default_font_size': 42, 'typeset.auto_font_size': false });
});

it('离页后的队列先排空，恢复期间拒绝新写入和重复恢复，重进设置只看到恢复值', async () => {
  const old = gate();
  const restore = gate();
  let value = 0;
  invoke.mockReset().mockImplementation(async (cmd, args) => {
    if (cmd === 'set_setting_value') {
      await old.done;
      value = args.value;
    }
    if (cmd === 'restore_backup') {
      expect(value).toBe(2);
      await restore.done;
      value = 9;
    }
    return { value };
  });
  const writes = [savePreference('key', 1), savePreference('key', 2)];
  const reentry = api.getSettingsMap();
  const replacing = api.restoreBackup('fixture.zip');
  await expect(savePreference('key', 3)).rejects.toThrow(/恢复/);
  await expect(api.restoreBackup('other.zip')).rejects.toThrow(/重复/);
  expect(invoke).toHaveBeenCalledTimes(1);
  old.open();
  await Promise.all(writes);
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('restore_backup', expect.anything()));
  await expect(savePreference('key', 4)).rejects.toThrow(/恢复/);
  restore.open();
  await replacing;
  expect(await reentry).toEqual({ value: 9 });
  await savePreference('key', 5);
  expect(value).toBe(5);
});

it('写入和恢复失败都不会阻塞后续操作', async () => {
  invoke.mockReset().mockRejectedValueOnce(new Error('write')).mockRejectedValueOnce(new Error('restore'))
    .mockResolvedValue({ ok: true });
  await expect(savePreference('key', 1)).rejects.toThrow('write');
  await expect(api.restoreBackup('bad.zip')).rejects.toThrow('restore');
  await savePreference('key', 2);
  expect(await api.getSettingsMap()).toEqual({ ok: true });
});
