import { useState } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Input, Select } from '@/components/ui/Input';
import type { PromptTemplateItem, SavePromptTemplateInput } from '@/lib/types';

interface PromptTemplatesSectionProps {
  templates: PromptTemplateItem[];
  activeId: string;
  onSelect: (id: string) => void;
  pending: boolean;
  onSaveTemplate: (input: SavePromptTemplateInput) => Promise<boolean>;
  onDeleteTemplate: (id: string) => Promise<void>;
}

export function PromptTemplatesSection({
  templates, activeId, onSelect, pending,
  onSaveTemplate,
  onDeleteTemplate,
}: PromptTemplatesSectionProps) {
  const [deleting, setDeleting] = useState<PromptTemplateItem | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const active = templates.find((t) => t.id === activeId) ?? templates[0];
  const [name, setName] = useState('');
  const [category, setCategory] = useState<SavePromptTemplateInput['category']>('custom');
  const [sysPrompt, setSysPrompt] = useState('');
  const [userPrompt, setUserPrompt] = useState('');

  const fill = (t?: PromptTemplateItem) => {
    setEditing(t && !t.is_builtin ? t.id : null);
    setName(t?.is_builtin ? t.name + ' 副本' : t?.name ?? '');
    setCategory((t?.category ?? 'custom') as SavePromptTemplateInput['category']);
    setSysPrompt(t?.system_prompt ?? '');
    setUserPrompt(t?.user_prompt ?? '');
  };

  const handleAdd = async () => {
    if (!name.trim() || !sysPrompt.trim()) return;
    setSaving(true);
    const saved = await onSaveTemplate({
      id: editing,
      name: name.trim(),
      category,
      system_prompt: sysPrompt.trim(),
      user_prompt: userPrompt.trim() || '请严格遵守术语表输出译文。',
    });
    // 保存失败时保留已输入的内容，避免模板重名等后端报错后需要全部重输
    setSaving(false);
    if (!saved) return;
    fill();
  };

  return (
    <Card className="p-5">
      <h2 className="text-base font-semibold text-[var(--ink)]">
        翻译提示词模板
      </h2>
      <label className="mt-3 flex flex-wrap items-center gap-2 text-sm">工作台默认模板
        <Select className="min-w-0 max-w-full" value={active?.id ?? ''} disabled={pending || !templates.length}
          onChange={(e) => onSelect(e.target.value)}>
          {templates.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
        </Select>
      </label>
      <p className="mt-2 text-xs text-[var(--ink-muted)]">下次进入工作台时使用。在工作台切换模板也会更新此偏好。离开设置前请保存编辑内容。</p>
      <div className="mt-3 grid gap-3 xl:grid-cols-2">
        {templates.map((t) => (
          <div
            key={t.id}
            className="flex flex-col justify-between rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3 text-xs"
          >
            <div>
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-[var(--ink)]">{t.name}</span>
                <div className="flex items-center gap-1">
                  <Badge tone={t.is_builtin ? 'accent' : 'neutral'}>
                    {t.is_builtin ? '内置' : '自定义'}
                  </Badge>
                  {!t.is_builtin && (
                    <Button
                      size="icon"
                      variant="ghost"
                      aria-label={`删除模板${t.name}`}
                      title={active === t ? '请先切换默认模板' : '删除模板'}
                      disabled={pending || active === t || editing === t.id || saving}
                      onClick={() => setDeleting(t)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                    </Button>
                  )}
                </div>
              </div>
              <details className="mt-2 text-[var(--ink-secondary)]">
                <summary className="cursor-pointer">查看完整指令</summary>
                <p className="mt-2 whitespace-pre-wrap">系统指令　{t.system_prompt}</p>
                <p className="mt-2 whitespace-pre-wrap">补充指令　{t.user_prompt}</p>
              </details>
              <Button className="mt-2" size="sm" variant="outline" disabled={saving || !!(name || sysPrompt || userPrompt)}
                onClick={() => fill(t)}>{t.is_builtin ? '复制为自定义模板' : '编辑模板'}</Button>
            </div>
          </div>
        ))}
      </div>

      <fieldset disabled={saving} className="mt-4 grid gap-2 border-t border-[var(--border)] pt-4 md:grid-cols-[1fr_140px]">
        <Input
          aria-label="模板名称" value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="新建自定义模板名称（如：热血少年漫）"
        />
        <Select
          aria-label="模板分类" value={category}
          onChange={(e) => setCategory(e.target.value as SavePromptTemplateInput['category'])}
        >
          <option value="custom">自定义分类</option>
          <option value="ja_casual">日漫口语</option>
          <option value="ko_webtoon">韩漫条漫</option>
          <option value="literal">直译校对</option>
        </Select>
        <textarea aria-label="系统指令" rows={5}
          className="rounded-lg border border-[var(--border)] p-3 text-sm md:col-span-2"
          value={sysPrompt}
          onChange={(e) => setSysPrompt(e.target.value)}
          placeholder="System Prompt（角色定位、文风与语气要求）"
        />
        <div className="flex gap-2 md:col-span-2">
          <textarea aria-label="补充指令" rows={3} className="min-w-0 flex-1 rounded-lg border border-[var(--border)] p-3 text-sm"
            value={userPrompt}
            onChange={(e) => setUserPrompt(e.target.value)}
            placeholder="User Prompt（可选补充指令）"
          />
          <Button size="sm" variant="primary" disabled={!name.trim() || !sysPrompt.trim() || saving} onClick={() => void handleAdd()}>
            <Plus className="h-3.5 w-3.5" />
            {editing ? '保存修改' : '添加模板'}
          </Button>
        </div>
        {(editing || name || sysPrompt || userPrompt) && <Button variant="ghost" onClick={() => fill()}>取消编辑</Button>}
      </fieldset>
      <ConfirmDialog open={!!deleting} title="删除自定义模板？"
        description={`将删除「${deleting?.name ?? ''}」，已完成的翻译不受影响。`} destructive confirmLabel="删除"
        onCancel={() => setDeleting(null)} onConfirm={() => {
          if (deleting) void onDeleteTemplate(deleting.id);
          setDeleting(null);
        }} />
    </Card>
  );
}
