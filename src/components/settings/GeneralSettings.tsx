import { Card } from '@/components/ui/Card';

const options = [
  ['close_to_tray', true, '关闭窗口时最小化到系统托盘', '点击 × 后继续翻译和导出。双击托盘图标，或再次打开程序即可恢复窗口。'],
  ['stop_services', true, '退出软件时关闭自动启动的模型服务', '只关闭本软件启动的服务及其子进程。手动启动的服务不受影响。'],
  ['start_hidden', false, '启动时自动隐藏到系统托盘', '首次启动时不显示主窗口。再次运行程序会打开已有窗口。'],
  ['autostart', false, '开机自动启动', '登录 Windows 后从当前路径启动。移动便携目录前请先关闭此项。'],
] as const;

export function GeneralSettings({values, save}: {
  values: Record<string, unknown>;
  save: (key:string, value:boolean) => Promise<void>;
}) {
  return <Card className="space-y-4 p-5">
    <div>
      <h2 className="font-semibold">窗口与系统托盘</h2>
      <p className="mt-1 text-xs text-[var(--ink-muted)]">右键托盘图标可查看进度、释放显存和内存或完全退出软件。</p>
    </div>
    {options.map(([name, fallback, label, note]) => {
      const key = 'desktop.' + name;
      const unavailable = name === 'autostart' && values['desktop.autostart_available'] === false;
      return <label key={key} className="flex items-start gap-3 text-sm">
        <input className="mt-1" type="checkbox" aria-label={label} disabled={unavailable}
          checked={Boolean(values[key] ?? fallback)} onChange={e => void save(key, e.target.checked)} />
        <span>{label}<span className="mt-1 block text-xs text-[var(--ink-muted)]">{unavailable ? '仅支持 Windows' : note}</span></span>
      </label>;
    })}
    <p className="text-xs text-[var(--ink-secondary)]">启用关闭到托盘后，闲置释放只卸载模型权重，保留服务进程。下次翻译可能需要重新加载权重。</p>
  </Card>;
}
