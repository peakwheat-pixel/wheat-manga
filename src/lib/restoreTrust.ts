/** 确认只绑定后端给出的本次来源摘要。无法识别的错误不得触发授权重试。 */
export function parseRestoreTrust(message: string) {
  const match = /(?:^|:\s*)NM_TRUST_SOURCES:([a-f0-9]{64})\r?\n([\s\S]+)/.exec(message);
  if (!match || !match[2].trim()) return null;
  return { digest: match[1], preview: match[2] };
}
