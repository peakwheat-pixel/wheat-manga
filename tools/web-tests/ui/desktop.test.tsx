import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { GeneralSettings } from '@/components/settings/GeneralSettings';
import { PipelineDefaultsCard } from '@/components/settings/PipelineDefaultsCard';
import { prepareQuit } from '@/lib/desktop';
import { setActivity, setExporting } from '@/lib/workbenchActivity';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({invoke}));
afterEach(() => {cleanup(); vi.restoreAllMocks();invoke.mockReset();});

it('常规设置四个默认值及保存键对应真实功能', () => {
  const save = vi.fn().mockResolvedValue(undefined);
  render(<GeneralSettings values={{}} save={save}/>);
  const boxes = screen.getAllByRole('checkbox') as HTMLInputElement[];
  expect(boxes.map(x => x.checked)).toEqual([true,true,false,false]);
  boxes.forEach(x => fireEvent.click(x));
  expect(save.mock.calls).toEqual([['desktop.close_to_tray',false],['desktop.stop_services',false],
    ['desktop.start_hidden',true],['desktop.autostart',true]]);
});

it('常驻优先于旧的闲置杀进程设置，关闭常驻后恢复旧偏好', () => {
  const renderCard = (tray:boolean) => <PipelineDefaultsCard settingsMap={{
    'desktop.close_to_tray':tray,'vram.kill_llm_on_idle':true,
  }} onSetSetting={vi.fn()}/>;
  const {rerender} = render(renderCard(true));
  const box = screen.getByLabelText('闲置释放时结束本软件启动的本机翻译服务') as HTMLInputElement;
  expect(box.disabled && !box.checked).toBe(true);
  rerender(renderCard(false));
  expect(!box.disabled && box.checked).toBe(true);
});

it('拒绝退出不终止任务，确认后传递导出及流水线取消信号', async () => {
  vi.spyOn(window,'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true);
  const cancel = vi.fn();
  window.addEventListener('desktop:stop-export',cancel);
  setExporting(true);
  try {
    expect(await prepareQuit('导出')).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
    expect(cancel).not.toHaveBeenCalled();
    expect(await prepareQuit('导出')).toBe(true);
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith('cancel_pipeline');
  } finally {
    setExporting(false);
    window.removeEventListener('desktop:stop-export',cancel);
  }
});

it('精修保存结束后重新检查是否仍有导出，拒绝退出时保留导出', async () => {
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  setExporting(true);
  setActivity('saving');
  try {
    const result = prepareQuit('保存精修');
    expect(confirm).not.toHaveBeenCalled();
    setActivity(null);
    expect(await result).toBe(false);
    expect(confirm).toHaveBeenCalledWith(expect.stringContaining('导出'));
    expect(invoke).not.toHaveBeenCalled();
  } finally {
    setActivity(null);
    setExporting(false);
  }
});
