import { useState } from 'react';
import { Archive, Copy, FileText, FolderOpen, RotateCcw, Trash2 } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import type { BackupEntry } from '@/lib/types';
import { formatBytes } from '@/lib/utils';

interface BackupSectionProps {
  dataRoot: string;
  isPortable: boolean;
  backupsDir: string;
  logsDir: string;
  backups: BackupEntry[];
  onCreateBackup: (includeCleanCache: boolean) => Promise<void>;
  restoreDisabled?: boolean;
  onRestoreBackup: (filename: string) => Promise<void>;
  onDeleteBackup: (filename: string) => Promise<void>;
  onOpenBackupsDir: () => void;
  onOpenLogsDir: () => void;
  onCopyErrorLogs: () => Promise<void>;
  onClearErrorLogs: () => Promise<void>;
}

export function BackupSection({
  dataRoot,
  isPortable,
  backupsDir,
  logsDir,
  backups,
  onCreateBackup,
  onRestoreBackup, restoreDisabled,
  onDeleteBackup,
  onOpenBackupsDir,
  onOpenLogsDir,
  onCopyErrorLogs,
  onClearErrorLogs,
}: BackupSectionProps) {
  const [includeCache, setIncludeCache] = useState(false);
  const [clearLogs, setClearLogs] = useState(false);
  const [busy, setBusy] = useState(false);
  const [restoringFile, setRestoringFile] = useState<string | null>(null);
  const [deletingFile, setDeletingFile] = useState<string | null>(null);

  const handleCreate = async () => {
    setBusy(true);
    try {
      await onCreateBackup(includeCache);
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmRestore = async () => {
    if (!restoringFile) return;
    const target = restoringFile;
    setRestoringFile(null);
    setBusy(true);
    try {
      await onRestoreBackup(target);
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmDelete = async () => {
    if (!deletingFile) return;
    const target = deletingFile;
    setDeletingFile(null);
    setBusy(true);
    try {
      await onDeleteBackup(target);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card className="p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-base font-semibold text-[var(--ink)]">数据隔离与整库备份 / 恢复</h2>
          <p className="mt-1 text-xs text-[var(--ink-muted)] break-all">
            当前根目录（{isPortable ? '便携模式' : '独立 AppData'}）：{dataRoot}
          </p>
          <p className="mt-0.5 text-xs text-[var(--ink-muted)] break-all">备份目录：{backupsDir}</p>
          <p className="mt-0.5 text-xs text-[var(--ink-muted)] break-all">
            错误日志目录：{logsDir || '加载中...'}（结构化报错记录于 errors.jsonl，分享前请检查并移除私人信息）
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant="outline" onClick={onOpenLogsDir}>
            <FileText className="h-3.5 w-3.5" />
            打开日志目录
          </Button>
          <Button size="sm" variant="outline" onClick={() => void onCopyErrorLogs()}>
            <Copy className="h-3.5 w-3.5" />
            复制最近错误日志
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setClearLogs(true)}>
            清空日志
          </Button>
          <Button size="sm" variant="outline" onClick={onOpenBackupsDir}>
            <FolderOpen className="h-3.5 w-3.5" />
            打开备份目录
          </Button>
          <Button size="sm" variant="primary" disabled={busy} onClick={handleCreate}>
            <Archive className="h-3.5 w-3.5" />
            立即备份 (.zip)
          </Button>
        </div>
      </div>

      <label className="mt-3 flex items-center gap-2 text-xs text-[var(--ink-secondary)] cursor-pointer select-none">
        <input
          type="checkbox"
          checked={includeCache}
          onChange={(e) => setIncludeCache(e.target.checked)}
          className="rounded border-[var(--border)]"
        />
        <span>连同精修擦除底图缓存（cache/clean/）一起打包（用于跨机完整迁移）</span>
      </label>

      <div className="mt-4 space-y-2">
        {backups.length === 0 ? (
          <div className="rounded-lg border border-dashed border-[var(--border)] bg-[var(--bg)] p-3 text-xs text-[var(--ink-muted)]">
            暂无备份记录。点击右上角「立即备份 (.zip)」可通过 SQLite Online Backup API 导出一致性快照。
          </div>
        ) : (
          backups.map((b) => (
            <div
              key={b.filename}
              className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--bg)] px-3 py-2 text-xs"
            >
              <div>
                <div className="font-mono font-medium text-[var(--ink)]">{b.filename}</div>
                <div className="text-[var(--ink-muted)]">{formatBytes(b.size_bytes)}</div>
              </div>
              <div className="flex items-center gap-1.5">
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => setRestoringFile(b.filename)}
                >
                  <RotateCcw className="h-3.5 w-3.5" />
                  恢复此备份
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => setDeletingFile(b.filename)}
                >
                  <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                  删除
                </Button>
              </div>
            </div>
          ))
        )}
      </div>

      <ConfirmDialog open={clearLogs} title="清空错误日志？" description="现有错误记录将被永久删除，不影响漫画和备份。"
        destructive confirmLabel="清空日志" onCancel={() => setClearLogs(false)}
        onConfirm={() => { setClearLogs(false); void onClearErrorLogs(); }} />
      <ConfirmDialog
        open={restoringFile !== null}
        confirmDisabled={restoreDisabled}
        title="确认恢复整库备份？"
        description={
          restoringFile
            ? `恢复 ${restoringFile} 前会自动执行 PRAGMA integrity_check 并把当前数据库备份留底为 pre-restore-*.zip。恢复将整库替换当前书架与随包缓存，不是增量合并；现有数据以 pre-restore 留底，可再次恢复撤销。`
            : ''
        }
        confirmLabel="确认恢复"
        cancelLabel="取消"
        destructive
        onConfirm={handleConfirmRestore}
        onCancel={() => setRestoringFile(null)}
      />

      <ConfirmDialog
        open={deletingFile !== null}
        title="确认删除该备份？"
        description={deletingFile ? `将永久删除备份文件 ${deletingFile}，此操作不可撤销。` : ''}
        confirmLabel="确认删除"
        cancelLabel="取消"
        destructive
        onConfirm={handleConfirmDelete}
        onCancel={() => setDeletingFile(null)}
      />
    </Card>
  );
}
