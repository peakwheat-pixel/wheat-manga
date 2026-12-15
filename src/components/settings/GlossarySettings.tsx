import { useState } from 'react';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import { GlossaryModal } from '@/components/workbench/GlossaryModal';
import { api } from '@/lib/tauri';
import type { BookSummary } from '@/lib/types';

export function GlossarySettings() {
  const [books, setBooks] = useState<BookSummary[]>();
  const [book, select] = useState('');
  const [open, show] = useState(false);
  const [error, report] = useState('');
  return <>
    <div className="flex flex-wrap items-center gap-2 text-xs">
      <Button size="sm" onClick={() => { select(''); show(true); }}>管理全局术语</Button>
      {!books ? <Button size="sm" onClick={() => void api.listBooks().then(setBooks).catch(e => report(String(e)))}>选择书籍管理术语</Button>
        : <Select className="max-w-sm" aria-label="选择术语表所属书籍" value="" onChange={e => {
          if (e.target.value) { select(e.target.value); show(true); }
        }}>
          <option value="">{books.length ? '选择书籍，管理本书术语…' : '请先在书架导入书籍'}</option>
          {books.map(b => <option key={b.id} value={b.id}>{b.title} · {b.page_count} 页</option>)}
        </Select>}
      {error && <span role="alert">{error}</span>}
    </div>
    {open && <GlossaryModal settings open bookId={book || null} onClose={() => show(false)} onNotify={(_, msg) => report(msg)} />}
  </>;
}
