import type { ChapterKind } from '@/lib/tauri_bookshelf';

function fmtDec(main: number, sub: number | null): string {
  return sub != null && sub > 0 ? `${main}.${sub}` : String(main);
}

/** 根据用户切换的类型（话 / 卷 / 番外）即时重算规范章节名（不把副标题直接拼在话数后） */
export function formatChapterTitleByKind(
  kind: ChapterKind,
  volume: number | null,
  mainNum: number | null,
  subNum: number | null,
  fallback: string,
): string {
  const fb = fallback.trim();
  const num = mainNum ?? volume;
  if (kind === 'volume') {
    const v = volume ?? mainNum;
    return v != null ? `第 ${v} 卷` : fb || '未命名卷';
  }
  if (kind === 'extra') {
    if (volume != null && mainNum != null) return `第 ${volume} 卷 番外 ${fmtDec(mainNum, subNum)}`;
    if (num != null) return `番外 ${fmtDec(num, subNum)}`;
    if (volume != null) return `第 ${volume} 卷 番外`;
    return '番外';
  }
  if (volume != null && mainNum != null) return `第 ${volume} 卷 第 ${fmtDec(mainNum, subNum)} 话`;
  if (num != null) return `第 ${fmtDec(num, subNum)} 话`;
  return fb || '未命名章节';
}
