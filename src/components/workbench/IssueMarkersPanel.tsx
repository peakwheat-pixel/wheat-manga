import { useRef, useState } from 'react';
import { CheckCircle2, MapPin, RotateCcw, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import type { IssueKind, IssueMarkerItem, PageItem } from '@/lib/types';

const KIND_LABELS: Record<IssueKind, string> = {
  translation: '译文',
  inpaint: '擦除',
  typeset: '排版',
  ocr: '识别',
  other: '其他',
};

interface IssueMarkersPanelProps {
  issues: IssueMarkerItem[];
  pages: PageItem[];
  activePageId: string | null;
  focusedIssueId: string | null;
  pendingPin: { posX: number; posY: number; regionId?: string } | null;
  onCancelPin: () => void;
  onCreateIssue: (input: {
    kind: IssueKind;
    note: string;
    posX: number | null;
    posY: number | null;
    regionId?: string | null;
  }) => Promise<boolean>;
  onUpdateIssue: (id: string, kind: IssueKind, note: string, state: 'open' | 'resolved') => void;
  onDeleteIssue: (id: string) => void;
  onJumpToIssue: (issue: IssueMarkerItem) => void;
}

export function IssueMarkersPanel(props: IssueMarkersPanelProps) {
  const {
    issues, pages, activePageId, focusedIssueId, pendingPin,
    onCancelPin, onCreateIssue, onUpdateIssue, onDeleteIssue, onJumpToIssue,
  } = props;

  const [filter, setFilter] = useState<'open' | 'page' | 'all'>('open');
  const [kind, setKind] = useState<IssueKind>('translation');
  const [note, setNote] = useState('');
  const noteRef = useRef('');
  const submittingRef = useRef(false);
  const [submitting, setSubmitting] = useState(false);

  const pageIndexMap = new Map(pages.map((p) => [p.id, p.page_index + 1]));
  const filtered = issues.filter((m) => {
    if (filter === 'open') return m.state === 'open';
    if (filter === 'page') return m.page_id === activePageId;
    return true;
  });

  const submitIssue = async (allowEmpty: boolean) => {
    const submitted = noteRef.current.trim();
    if (!activePageId || submittingRef.current || (!allowEmpty && !submitted)) return;
    submittingRef.current = true;
    setSubmitting(true);
    try {
      // 创建成功才清空备注：失败时留着，用户不用重打一遍
      const ok = await onCreateIssue({
        kind,
        note: submitted || `${KIND_LABELS[kind]}待核查`,
        posX: pendingPin ? pendingPin.posX : null,
        posY: pendingPin ? pendingPin.posY : null,
        regionId: pendingPin?.regionId ?? null,
      });
      // 等待保存期间又改过备注的话，保留新输入的内容
      if (ok && noteRef.current.trim() === submitted) {
        noteRef.current = '';
        setNote('');
      }
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  };

  return (
    <div className="flex h-full flex-col overflow-hidden p-3 text-xs">
      <div className="space-y-2 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-2.5">
        {pendingPin && (
          <div className="flex items-center justify-between rounded bg-amber-50 px-2 py-1 text-amber-800">
            <span>
              <MapPin className="mr-1 inline h-3 w-3" />
              待钉坐标 ({Math.round(pendingPin.posX * 100)}%, {Math.round(pendingPin.posY * 100)}%)
            </span>
            <button type="button" onClick={onCancelPin} className="underline cursor-pointer">
              改为整页
            </button>
          </div>
        )}
        <div className="flex gap-1.5">
          <Select className="w-24" value={kind} onChange={(e) => setKind(e.target.value as IssueKind)}>
            {Object.entries(KIND_LABELS).map(([k, label]) => (
              <option key={k} value={k}>{label}</option>
            ))}
          </Select>
          <Input
            value={note}
            placeholder={pendingPin ? '输入该坐标待修说明...' : '记录整页问题备注...'}
            onChange={(e) => {
              noteRef.current = e.target.value;
              setNote(e.target.value);
            }}
            onKeyDown={(e) => {
              if (e.key !== 'Enter' || e.repeat || e.nativeEvent.isComposing) return;
              void submitIssue(false);
            }}
          />
        </div>
        <Button size="sm" variant="primary" disabled={!activePageId || submitting} onClick={() => void submitIssue(true)} className="w-full">
          <MapPin className="h-3.5 w-3.5" />
          {pendingPin ? '确认保存坐标问题' : '添加整页问题标记'}
        </Button>
      </div>

      <div className="my-2 flex gap-1">
        {([
          ['open', `待修 (${issues.filter((i) => i.state === 'open').length})`],
          ['page', '当前页'],
          ['all', `全部 (${issues.length})`],
        ] as const).map(([key, label]) => (
          <Button key={key} size="sm" variant={filter === key ? 'secondary' : 'ghost'} onClick={() => setFilter(key)}>
            {label}
          </Button>
        ))}
      </div>

      <div className="flex-1 space-y-2 overflow-y-auto">
        {filtered.length === 0 ? (
          <div className="py-8 text-center text-[var(--ink-muted)]">
            暂无符合条件的问题打点。可在顶部切换「钉选问题」在画布直接点选位置。
          </div>
        ) : (
          filtered.map((m) => (
            <div
              key={m.id}
              onClick={() => onJumpToIssue(m)}
              className={`cursor-pointer rounded-lg border p-2 transition-colors ${
                focusedIssueId === m.id
                  ? 'border-amber-500 bg-amber-50/60'
                  : 'border-[var(--border)] bg-[var(--bg)] hover:bg-[var(--surface-muted)]'
              }`}
            >
              <div className="flex items-center justify-between gap-1">
                <div className="flex items-center gap-1">
                  <Badge tone={m.state === 'open' ? 'danger' : 'success'}>
                    {m.state === 'open' ? '待修' : '已解决'}
                  </Badge>
                  <Badge tone="neutral">{KIND_LABELS[m.kind] ?? m.kind}</Badge>
                  <span className="text-[var(--ink-muted)]">
                    第 {pageIndexMap.get(m.page_id) ?? '?'} 页
                    {m.pos_x !== null && m.pos_y !== null
                      ? ` (${Math.round(m.pos_x * 100)}%,${Math.round(m.pos_y * 100)}%)`
                      : ' · 整页'}
                  </span>
                </div>
              </div>
              <p className="mt-1 text-[var(--ink)]">{m.note || '（无备注）'}</p>
              <div className="mt-1.5 flex justify-end gap-1" onClick={(e) => e.stopPropagation()}>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() =>
                    onUpdateIssue(m.id, m.kind, m.note, m.state === 'open' ? 'resolved' : 'open')
                  }
                >
                  {m.state === 'open' ? (
                    <>
                      <CheckCircle2 className="h-3 w-3 text-emerald-600" />
                      消项
                    </>
                  ) : (
                    <>
                      <RotateCcw className="h-3 w-3" />
                      重开
                    </>
                  )}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onDeleteIssue(m.id)} aria-label="删除问题标记">
                  <Trash2 className="h-3 w-3 text-[var(--danger)]" />
                </Button>
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
