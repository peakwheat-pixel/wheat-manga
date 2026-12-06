/** 解析 1-based 页码范围表达式（如 "1-5, 8, 12-15"）为去重排序后的 0-based 索引列表 */
export function parsePageRange(
  input: string,
  totalPages: number,
): { indices: number[] | null; error: string | null } {
  const trimmed = input.trim();
  if (!trimmed) {
    return { indices: null, error: null };
  }
  if (totalPages <= 0) {
    return { indices: null, error: '当前书籍暂无页面' };
  }
  const normalized = trimmed.replaceAll('，', ',').replaceAll('、', ',');
  const tokens = normalized.split(',').map((s) => s.trim()).filter(Boolean);
  if (tokens.length === 0) {
    return { indices: null, error: '页码范围格式无效' };
  }

  const picked = new Set<number>();
  for (const tok of tokens) {
    const single = /^(\d+)$/.exec(tok);
    if (single) {
      const p = Number(single[1]);
      if (!Number.isInteger(p) || p < 1 || p > totalPages) {
        return { indices: null, error: `页码 ${p} 超出范围 (1-${totalPages})` };
      }
      picked.add(p - 1);
      continue;
    }
    const range = /^(\d+)\s*-\s*(\d+)$/.exec(tok);
    if (range) {
      const start = Number(range[1]);
      const end = Number(range[2]);
      if (start < 1 || end > totalPages || start > end) {
        return { indices: null, error: `无效区间 "${tok}"，需满足 1 <= 起 <= 止 <= ${totalPages}` };
      }
      for (let p = start; p <= end; p += 1) {
        picked.add(p - 1);
      }
      continue;
    }
    return { indices: null, error: `无法识别页码片段 "${tok}"，示例: 1-5, 8, 12-15` };
  }

  return {
    indices: Array.from(picked).sort((a, b) => a - b),
    error: null,
  };
}
