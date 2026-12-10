import type { RegionItem } from '@/lib/types';

export interface Snapshot {
  regions: RegionItem[];
  links: { id: string; region_id: string | null }[];
}

/** 这一步改了什么，决定撤销时怎么做、怎么提示 */
export type HistoryKind =
  /** 普通精修 */
  | 'edit'
  /** 后端整体变更（单框重译、OCR、应用排版、流水线）：撤销时以最新版本为基线，把变更前的内容写回 */
  | 'external'
  /** 底图像素操作（笔刷、重擦）：底图改不回去，撤销时只提示 */
  | 'pixels';

export interface HistoryStep {
  snapshot: Snapshot;
  kind: HistoryKind;
}

/** 每页最多保留的撤销步数 */
export const MAX_HISTORY_STEPS = 50;
/** 最多保留多少页的历史：更久没动过的页出栈丢弃，翻完整本书后内存不会线性增长 */
export const MAX_HISTORY_PAGES = 20;

interface PageHistoryEntry {
  past: HistoryStep[];
  future: HistoryStep[];
}

function cloneSnapshot(snapshot: Snapshot): Snapshot {
  return typeof structuredClone === 'function'
    ? structuredClone(snapshot)
    : (JSON.parse(JSON.stringify(snapshot)) as Snapshot);
}

/** 按 pageId 隔离的页面级 Undo / Redo 历史栈，与界面框架无关。
 *  支持 peek / commit 两阶段：写入成功才出栈，写入失败不丢历史 */
export class PageHistoryStore {
  private pages = new Map<string, PageHistoryEntry>();
  private listeners = new Set<() => void>();

  /** 当前留有历史的页数 */
  pageCount(): number {
    return this.pages.size;
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  }

  private bump(): void {
    this.listeners.forEach((notify) => notify());
  }

  /** 取出该页的栈并把它记为「最近使用」 */
  private touch(pageId: string): PageHistoryEntry {
    let entry = this.pages.get(pageId);
    // Map 保持插入顺序：重新插入即最近使用，超出上限时丢掉最久没动过的页
    if (entry) this.pages.delete(pageId);
    entry ??= { past: [], future: [] };
    this.pages.set(pageId, entry);
    while (this.pages.size > MAX_HISTORY_PAGES) {
      const oldest = this.pages.keys().next().value as string | undefined;
      if (oldest === undefined || oldest === pageId) break;
      this.pages.delete(oldest);
    }
    return entry;
  }

  private entry(pageId: string): PageHistoryEntry | undefined {
    return this.pages.get(pageId);
  }

  /** 记下一步操作之前的样子；新的一步会让重做分支失效 */
  push(pageId: string, before: Snapshot, kind: HistoryKind = 'edit'): void {
    const entry = this.touch(pageId);
    entry.past.push({ snapshot: cloneSnapshot(before), kind });
    if (entry.past.length > MAX_HISTORY_STEPS) entry.past.shift();
    entry.future = [];
    this.bump();
  }

  /** 该页栈里可撤销的步数 */
  undoDepth(pageId: string): number {
    return this.entry(pageId)?.past.length ?? 0;
  }

  peekUndo(pageId: string): Snapshot | null {
    const step = this.entry(pageId)?.past.at(-1);
    return step ? cloneSnapshot(step.snapshot) : null;
  }

  /** 最早可撤销的那一步是什么类型 */
  peekUndoKind(pageId: string): HistoryKind | null {
    return this.entry(pageId)?.past.at(-1)?.kind ?? null;
  }

  /** 撤销已写入：出栈，并把撤销前的样子记为可重做 */
  commitUndo(pageId: string, current: Snapshot): void {
    const entry = this.entry(pageId);
    const step = entry?.past.pop();
    if (!entry || !step) return;
    entry.future.push({ snapshot: cloneSnapshot(current), kind: step.kind });
    this.bump();
  }

  peekRedo(pageId: string): Snapshot | null {
    const step = this.entry(pageId)?.future.at(-1);
    return step ? cloneSnapshot(step.snapshot) : null;
  }

  /** 重做已写入：出栈，并把重做前的样子记为可撤销 */
  commitRedo(pageId: string, current: Snapshot): void {
    const entry = this.entry(pageId);
    const step = entry?.future.pop();
    if (!entry || !step) return;
    entry.past.push({ snapshot: cloneSnapshot(current), kind: step.kind });
    this.bump();
  }

  canUndo(pageId: string | null): boolean {
    return Boolean(pageId && this.undoDepth(pageId) > 0);
  }

  canRedo(pageId: string | null): boolean {
    return Boolean(pageId && (this.entry(pageId)?.future.length ?? 0) > 0);
  }

  clear(pageId: string): void {
    if (this.pages.delete(pageId)) this.bump();
  }

  /** 清掉除某一页之外的所有历史（流水线、整卷应用排版这类会改写全书页面版本号的操作结束后用） */
  clearExcept(keepPageId: string | null): void {
    const keep = keepPageId ? this.pages.get(keepPageId) : undefined;
    this.pages.clear();
    if (keep && keepPageId) this.pages.set(keepPageId, keep);
    this.bump();
  }

  clearAll(): void {
    if (this.pages.size > 0) {
      this.pages.clear();
      this.bump();
    }
  }
}
