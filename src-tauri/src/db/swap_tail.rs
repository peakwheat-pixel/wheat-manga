//! 整库替换的二级提交尾：让附属资源（如擦除底图缓存）与新数据库同成同败。

/// commit 仅在新库连接池启动成功后调用；rollback 仅在旧库文件确认还原后调用；
/// 二者都未被调用即表示现场保留不动（旧库也未能还原时交由人工处理）
pub struct SwapTail {
    on_commit: Option<Box<dyn FnOnce() + Send>>,
    on_rollback: Option<Box<dyn FnOnce() + Send>>,
}

impl SwapTail {
    /// 不带任何附属资源的替换：成功与失败都不需要收尾
    pub fn none() -> Self {
        Self {
            on_commit: None,
            on_rollback: None,
        }
    }

    pub fn new(
        on_commit: impl FnOnce() + Send + 'static,
        on_rollback: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            on_commit: Some(Box::new(on_commit)),
            on_rollback: Some(Box::new(on_rollback)),
        }
    }

    /// 新库已可用：丢弃旧代资源。失败只意味着残留垃圾，不影响已切换的新库
    pub(crate) fn commit(self) {
        if let Some(f) = self.on_commit {
            f();
        }
    }

    /// 旧库文件已还原：把附属资源恢复到与旧库一致的代次
    pub(crate) fn rollback(self) {
        if let Some(f) = self.on_rollback {
            f();
        }
    }
}
