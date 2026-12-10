/** 后端对「撤销基线已过期」这类错误加的固定标记（见 `repo_workbench_sync.rs` 的 `STALE_HISTORY_PREFIX`）。
 *  前端按它判断是否放弃撤销并重新加载，不再匹配中文文案 */
export const STALE_HISTORY_PREFIX = 'history_stale: ';

/** 错误到了前端是「参数或状态校验失败: …」这样的整串，所以按「包含」判断 */
export function isStaleHistoryError(err: unknown): boolean {
  return String(err).includes(STALE_HISTORY_PREFIX);
}

/** 给用户看之前去掉标记 */
export function stripStaleHistoryPrefix(err: unknown): string {
  return String(err).replace(STALE_HISTORY_PREFIX, '');
}
