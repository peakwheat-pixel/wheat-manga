//! 暂存目录的建立与归属标记

use std::fs;
use std::path::Path;

use crate::error::AppResult;

/// 暂存目录建好之后写入归属标记。标记写不进去时必须删掉刚建的目录再报错：
/// 启动清理只回收带 `.owner` 的目录，留着它就永远不会被回收
pub(crate) fn write_owner_marker(tmp_dir: &Path, session_id: &str) -> AppResult<()> {
    if let Err(err) = fs::write(tmp_dir.join(".owner"), session_id) {
        let _ = fs::remove_dir_all(tmp_dir);
        return Err(err.into());
    }
    Ok(())
}
