use serde::Serialize;
use thiserror::Error;

/// 应用统一错误类型，序列化为可读中文提示返回给前端
#[derive(Debug, Error)]
pub enum AppError {
    #[error("数据库操作失败: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("连接池异常: {0}")]
    Pool(#[from] r2d2::Error),

    #[error("文件读写失败: {0}")]
    Io(#[from] std::io::Error),

    #[error("压缩包读取或写入失败: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("PDF 解析失败: {0}")]
    Pdf(String),

    #[error("JSON 解析失败: {0}")]
    Json(#[from] serde_json::Error),

    #[error("凭据管理器操作失败: {0}")]
    Keyring(String),

    #[error("Bangumi 查询失败：{0}")]
    BookSearch(String),

    #[error("参数或状态校验失败: {0}")]
    Validation(String),

    #[error("{0}")]
    LocalInput(String),

    #[error("超出模型上下文或请求大小限制，请精简模板、术语或缩小处理范围")]
    ContextLimit,

    #[error("模型输出达到长度上限被截断（可能发生重复循环或单批过长）")]
    OutputTruncated,

    #[error("模型触发内容安全过滤，未返回译文（请检查画面/文本或切换无过滤模型）")]
    ContentFiltered,

    #[error("未找到目标记录: {0}")]
    NotFound(String),

    #[error("内部通道异常: {0}")]
    Channel(String),
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;
