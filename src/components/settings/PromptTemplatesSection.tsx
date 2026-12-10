import { useState } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Input, Select } from '@/components/ui/Input';
import type { PromptTemplateItem, SavePromptTemplateInput } from '@/lib/types';

interface PromptTemplatesSectionProps {
  templates: PromptTemplateItem[];
  onSaveTemplate: (input: SavePromptTemplateInput) => Promise<boolean>;
  onDeleteTemplate: (id: string) => Promise<void>;
}

export function PromptTemplatesSection({
  templates,
  onSaveTemplate,
  onDeleteTemplate,
}: PromptTemplatesSectionProps) {
  const [name, setName] = useState('');
  const [category, setCategory] = useState<SavePromptTemplateInput['category']>('custom');
  const [sysPrompt, setSysPrompt] = useState('');
  const [userPrompt, setUserPrompt] = useState('');

  const handleAdd = async () => {
    if (!name.trim() || !sysPrompt.trim()) return;
    const saved = await onSaveTemplate({
      id: null,
      name: name.trim(),
      category,
      system_prompt: sysPrompt.trim(),
      user_prompt: userPrompt.trim() || '请严格遵守术语表输出译文。',
    });
    // 保存失败时保留已输入的内容，避免模板重名等后端报错后需要全部重输
    if (!saved) return;
    setName('');
    setSysPrompt('');
    setUserPrompt('');
  };

  return (
    <Card className="p-5">
      <h2 className="text-base font-semibold text-[var(--ink)]">
        Prompt 模板管理（内置 3 套 + 自定义）
      </h2>
      <div className="mt-3 grid gap-3 md:grid-cols-3">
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
                      onClick={() => void onDeleteTemplate(t.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                    </Button>
                  )}
                </div>
              </div>
              <p className="mt-1.5 text-[var(--ink-secondary)]">{t.system_prompt}</p>
            </div>
          </div>
        ))}
      </div>

      <div className="mt-4 grid gap-2 border-t border-[var(--border)] pt-4 md:grid-cols-[1fr_140px]">
        <Input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="新建自定义模板名称（如：热血少年漫）"
        />
        <Select
          value={category}
          onChange={(e) => setCategory(e.target.value as SavePromptTemplateInput['category'])}
        >
          <option value="custom">自定义分类</option>
          <option value="ja_casual">日漫口语</option>
          <option value="ko_webtoon">韩漫条漫</option>
          <option value="literal">直译校对</option>
        </Select>
        <Input
          className="md:col-span-2"
          value={sysPrompt}
          onChange={(e) => setSysPrompt(e.target.value)}
          placeholder="System Prompt（角色定位、文风与语气要求）"
        />
        <div className="flex gap-2 md:col-span-2">
          <Input
            value={userPrompt}
            onChange={(e) => setUserPrompt(e.target.value)}
            placeholder="User Prompt（可选补充指令）"
          />
          <Button size="sm" variant="primary" onClick={() => void handleAdd()}>
            <Plus className="h-3.5 w-3.5" />
            添加模板
          </Button>
        </div>
      </div>
    </Card>
  );
}
