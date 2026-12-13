import { useEffect, useRef, useState } from 'react';
import { CircleHelp, X } from 'lucide-react';
import type { NavTab } from '@/lib/types';

const chapters: Record<NavTab, string> = {
  bookshelf: 'p06', workbench: 'p09', reader: 'p10', settings: 'p12',
};

function currentChapter(tab: NavTab) {
  const modal = document.activeElement?.closest<HTMLElement>('dialog[data-help-topic]');
  const settings = tab === 'settings' ? document.querySelector<HTMLElement>('main [data-help-topic]') : null;
  return modal?.dataset.helpTopic ?? settings?.dataset.helpTopic ?? chapters[tab];
}

export function HelpCenter({ activeTab, collapsed }: { activeTab: NavTab; collapsed: boolean }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const frame = useRef<HTMLIFrameElement>(null);
  const [chapter, setChapter] = useState<string | null>(null);

  function open(id: string) {
    if (dialog.current?.open) return;
    setChapter(id);
    dialog.current?.showModal();
  }

  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (event.key === 'F1' && !event.ctrlKey && !event.altKey && !event.metaKey) {
        event.preventDefault();
        if (!event.repeat) open(currentChapter(activeTab));
      }
      // 帮助标题栏获得焦点时，避免 Delete、翻页等事件传给底层工作台。
      if (dialog.current?.open) event.stopImmediatePropagation();
    };
    const message = (event: MessageEvent) => {
      if (frame.current && event.source === frame.current.contentWindow && event.data === 'nm-help-close') {
        dialog.current?.close();
      }
    };
    window.addEventListener('keydown', keydown, true);
    window.addEventListener('message', message);
    return () => {
      window.removeEventListener('keydown', keydown, true);
      window.removeEventListener('message', message);
    };
  }, [activeTab]);

  return (
    <>
      <button type="button" aria-label="使用帮助" aria-keyshortcuts="F1" title="使用帮助 · F1 查看当前功能"
        className="mb-3 flex w-full cursor-pointer items-center justify-center gap-2 rounded-lg py-2 text-sm text-[var(--ink-secondary)] hover:bg-[var(--accent-soft)] hover:text-[var(--accent)]"
        onClick={() => open('pREADME')}>
        <CircleHelp className="h-4 w-4" />
        {!collapsed && <><span>使用帮助</span><kbd className="ml-auto rounded border border-[var(--border)] px-1 text-xs">F1</kbd></>}
      </button>
      <dialog ref={dialog} aria-label="离线使用帮助" onClose={() => setChapter(null)}
        className="m-auto h-[92vh] w-[94vw] max-w-[1440px] overflow-hidden rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-xl">
        <div className="flex h-full flex-col text-left text-sm">
          <div className="flex items-center gap-4 px-4 py-2">
            <strong className="mr-auto">离线使用帮助</strong>
            {([['pREADME', '首页'], ['p03', '快速入门'], ['pREADME-2', '故障排查'], ['p17', '快捷键']] as const)
              .map(([id, label]) => (
                <button type="button" key={id} className="cursor-pointer hover:text-[var(--accent)]"
                  onClick={() => frame.current?.contentWindow?.postMessage({ topic: id }, '*')}>{label}</button>
              ))}
            <button type="button" aria-label="关闭帮助" title="关闭帮助 (Esc)" onClick={() => dialog.current?.close()}
              className="cursor-pointer rounded p-1 hover:bg-[var(--surface-muted)]"><X className="size-5" /></button>
          </div>
          {chapter && <iframe ref={frame} title="用户手册" className="min-h-0 w-full flex-1 border-0"
            sandbox="allow-scripts allow-downloads" src={`/help.html#${chapter}`} />}
        </div>
      </dialog>
    </>
  );
}
