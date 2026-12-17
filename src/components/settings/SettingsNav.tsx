import { Archive, Settings, Blocks, BookOpenText, Languages, Monitor, ScanText, Search, Type, X } from 'lucide-react';
import { useState } from 'react';
import { cn } from '@/lib/utils';

export const sections = {
  general: ['常规设置', Settings, 'p12', '托盘 关闭 窗口 退出 常驻 开机 启动 模型 服务 后台 阅读器 翻页 左翻 右翻 方向 鼠标 滚轮 键盘 目录'],
  typeset: ['排版样式', Type, 'p12', '字号 字体 颜色 字色 粗体 描边 行高 气泡 方向 对齐 横排 竖排 旁白 拟声词'],
  canvas: ['工作台画布', Monitor, 'p12', '原图 擦除图 对照 译文层 气泡框 打点 问题 显示'],
  fonts: ['字体管理', BookOpenText, 'p12', '系统字体 字体目录 外置字体 扫描 fonts ttf otf'],
  models: ['模型管理', Blocks, 'p04', '检测 OCR LaMa 擦除 超分 GPU CUDA 插件 权重 Token 显存 SHA'],
  pipeline: ['流水线策略', ScanText, 'p04', '置信度 检测 擦除 掩膜 拟声词 术语 翻译 超时 显存 卸载 空闲 LaMa 缓存 临时 目录 Basalt'],
  translation: ['翻译供应商', Languages, 'p05', '服务商 连接 接口 模型 API Key 密钥 凭据 看图纠错 VLM 思考 Ollama GPT OpenAI Gemini DeepSeek OpenCode Command Code 智谱 云端 网关 本地'],
  templates: ['提示词模板', BookOpenText, 'p05', '翻译 Prompt 自定义 系统指令'],
  backup: ['备份与日志', Archive, 'p14', '数据目录 便携 恢复 数据库 缓存 清空 错误 日志 ZIP'],
} as const;
export type Section = keyof typeof sections;

export function SettingsNav({ current, select }: { current: Section; select: (key: Section) => void }) {
  const [query, setQuery] = useState('');
  const results = (Object.keys(sections) as Section[]).filter((key) => {
    const [name, , , terms] = sections[key];
    const words = `${name} ${key} ${terms}`.toLowerCase();
    return query.trim().toLowerCase().split(/\s+/).every((word) => words.includes(word));
  });
  const choose = (key: Section) => { setQuery(''); select(key); };
  return (
    <nav aria-label="设置分类" className="space-y-3 lg:sticky lg:top-4">
      <div className="flex items-center gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 focus-within:border-[var(--accent)]">
        <Search className="size-4 shrink-0 text-[var(--ink-muted)]" />
        <input className="h-9 min-w-0 flex-1 bg-transparent text-sm outline-none" aria-label="搜索设置分类"
          placeholder="搜索设置分类" value={query} onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === 'Escape') setQuery('');
            if (e.key === 'Enter' && results[0]) choose(results[0]);
          }} />
        {query && <button aria-label="清空搜索" onClick={() => setQuery('')}><X className="size-4" /></button>}
      </div>
      <div className="flex flex-wrap gap-1 lg:flex-col">
        {results.map((key) => {
          const [name, Icon] = sections[key];
          return <button key={key} aria-current={current === key ? 'page' : undefined}
            onClick={() => choose(key)}
            className={cn('flex cursor-pointer items-center gap-2.5 rounded-lg px-3 py-2 text-sm font-medium transition-colors',
              current === key ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)]')}>
            <Icon className="size-4" />{name}
          </button>;
        })}
        {!results.length && <p role="status" className="p-2 text-xs text-[var(--ink-muted)]">未找到相关分类，试试「模型」或「翻译」。</p>}
      </div>
    </nav>
  );
}
