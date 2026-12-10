import { Component, type ErrorInfo, type ReactNode } from 'react';
import { Button } from '@/components/ui/Button';

interface ErrorBoundaryProps {
  children: ReactNode;
  /**
   * 这一层边界包住的页面名称（如「工作台」）。给了就是页面级边界：兜底界面只占满所在的内容区，
   * 导航等外壳保持可用，并提供「重试」；不给就是顶层边界，占满整个视口
   */
  scope?: string;
}

interface ErrorBoundaryState {
  error: Error | null;
}

/**
 * 错误边界：某个页面在渲染期抛出未预期异常时显示兜底界面，而不是让 React 卸载整棵组件树后白屏。
 * 顶层一处（`main.tsx`，不带 `scope`）；四个一级页面各自再包一层（带 `scope`），出错时只替换出问题的那一页，
 * 其余页面与导航照常可用。「重新加载界面」只重载前端页面，不会重启应用。
 */
export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: unknown): ErrorBoundaryState {
    return { error: error instanceof Error ? error : new Error(String(error)) };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error('[ErrorBoundary] 渲染异常', error, info.componentStack);
  }

  render() {
    if (!this.state.error) return this.props.children;
    const { scope } = this.props;
    return (
      <div
        role="alert"
        className={`flex flex-col items-center justify-center gap-3 p-8 text-center ${scope ? 'min-h-full' : 'min-h-screen'}`}
      >
        <h1 className="text-lg font-semibold text-[var(--ink)]">
          {scope ? `${scope}出现未预期的错误` : '界面出现未预期的错误'}
        </h1>
        <p className="max-w-xl text-sm leading-relaxed text-[var(--ink-secondary)]">
          {scope
            ? `这一页已无法继续显示，其他页面不受影响，可以直接切换过去。重试会重新进入这一页；${
                scope === '工作台' ? '尚未保存的精修修改可能已经丢失，' : ''
              }重新加载界面后可以回到上次保存的状态。`
            : '当前界面已无法继续显示。工作台里尚未保存的修改可能已经丢失，重新加载后可以回到上次保存的状态。'}
        </p>
        <pre className="max-w-xl overflow-auto rounded-lg border border-[var(--border)] bg-[var(--surface-muted)] p-3 text-left font-mono text-xs text-[var(--danger)]">
          {this.state.error.message || String(this.state.error)}
        </pre>
        <div className="flex gap-2">
          {scope && (
            <Button variant="secondary" onClick={() => this.setState({ error: null })}>
              重试
            </Button>
          )}
          <Button variant="primary" onClick={() => window.location.reload()}>
            重新加载界面
          </Button>
        </div>
      </div>
    );
  }
}
