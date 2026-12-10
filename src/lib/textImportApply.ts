export interface TextImportPageJob {
  pageId: string;
  /** 写入这一页的译文；抛出错误表示这一页失败 */
  apply: () => Promise<void>;
}

export interface TextImportApplyResult {
  /** 写入成功的页，按处理顺序 */
  okPageIds: string[];
  failed: { pageId: string; error: string }[];
}

/** 逐页回填导入的译文。单页失败不中断：后面的页继续处理，最后汇总成功与失败 */
export async function applyTextImportPageByPage(jobs: readonly TextImportPageJob[]): Promise<TextImportApplyResult> {
  const okPageIds: string[] = [];
  const failed: TextImportApplyResult['failed'] = [];
  for (const job of jobs) {
    try {
      await job.apply();
      okPageIds.push(job.pageId);
    } catch (err) {
      failed.push({ pageId: job.pageId, error: String(err) });
    }
  }
  return { okPageIds, failed };
}

/** 有页回填失败时的提示文字；`failedPages` 是给用户看的页号 */
export function describeTextImportFailure(input: {
  okPages: number;
  failedPages: string[];
  firstError: string | null;
}): string {
  const detail = input.firstError ? `；错误：${input.firstError}` : '';
  return `校对文本回填未全部完成：成功 ${input.okPages} 页，失败 ${input.failedPages.length} 页（第 ${input.failedPages.join('、')} 页）${detail}。`
    + '失败的页没有写入，可重新导入；已回填的页可按 Ctrl+Z 撤销';
}
