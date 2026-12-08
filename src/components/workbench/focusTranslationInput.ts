/** 等待 React 完成切框或展开属性栏渲染后，将焦点自动落回右侧译文编辑框 */
export function focusTranslationTextarea(selectAll = false): void {
  if (typeof window === 'undefined' || typeof document === 'undefined') return;
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      const el = document.querySelector<HTMLTextAreaElement>('textarea[data-nm-translation-input="true"]');
      if (!el || el.disabled) return;
      el.focus();
      if (selectAll) {
        el.select();
      } else {
        const len = el.value.length;
        el.setSelectionRange(len, len);
      }
    });
  });
}
