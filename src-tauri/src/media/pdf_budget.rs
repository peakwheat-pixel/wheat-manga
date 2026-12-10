//! PDF 通道的资源闸门（NM-014）。图片通道有 MAX_PAGE_BYTES 与 128MP 预检，PDF 通道原先没有任何对应限制。
//! lopdf 的 `decompressed_content` 是完整解压后才返回，事后检查拦不住分配，所以只能在解压前按声明值启发式拒绝。

use std::fs;
use std::path::Path;

use lopdf::Document;

use crate::error::{AppError, AppResult};

/// PDF 文件大小上限。`Document::load` 会把整档读进内存，对象展开后占用还要再翻几倍
pub(crate) const MAX_PDF_FILE_BYTES: u64 = 1024 * 1024 * 1024;
/// 页面图像流预估解压输出的上限
const MAX_STREAM_OUTPUT_BYTES: u64 = 512 * 1024 * 1024;
/// 压缩比超过这个值即拒绝。Deflate 对纯色数据的极限压缩比约 1032 倍，正常图像远低于此；
/// 上限取 1100 给压缩比逼近极限的大面积纯色页留出余量，避免把正常页面误判成炸弹
const MAX_COMPRESSION_RATIO: u64 = 1100;
/// 内容流 `q`（保存图形状态）的嵌套深度上限；PDF 规范只要求阅读器支持 28 层
pub(crate) const MAX_GSTATE_DEPTH: usize = 256;

/// 带文件大小上限的 `Document::load`
pub(crate) fn load_pdf_document(pdf_path: &Path) -> AppResult<Document> {
    let size = fs::metadata(pdf_path).map_err(|e| AppError::Pdf(format!("读取 PDF 文件信息失败: {e}")))?.len();
    check_file_size(size)?;
    Document::load(pdf_path).map_err(|e| AppError::Pdf(e.to_string()))
}

pub(crate) fn check_file_size(size: u64) -> AppResult<()> {
    if size > MAX_PDF_FILE_BYTES {
        return Err(AppError::Validation(format!(
            "PDF 文件超过 {}MB 上限，请拆分后再导入",
            MAX_PDF_FILE_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

/// 解压前按声明的位图尺寸预估输出：输出过大，或者与压缩后的流长度之比（压缩比）高得不正常时拒绝
pub(crate) fn check_stream_budget(
    page_num: u32,
    width: i64,
    height: i64,
    bpc: i64,
    color_space: Option<&str>,
    compressed_len: usize,
) -> AppResult<()> {
    let components: u64 = match color_space.unwrap_or("DeviceRGB") {
        "DeviceGray" => 1,
        "DeviceCMYK" => 4,
        _ => 3,
    };
    let estimated = (width.max(0) as u64)
        .saturating_mul(height.max(0) as u64)
        .saturating_mul(components)
        .saturating_mul(bpc.max(1) as u64)
        .div_ceil(8);
    let ratio = estimated / compressed_len.max(1) as u64;
    if estimated > MAX_STREAM_OUTPUT_BYTES || ratio > MAX_COMPRESSION_RATIO {
        return Err(AppError::Validation(format!(
            "PDF 第 {page_num} 页图像流疑似解压炸弹（预估解压输出约 {}MB，压缩比约 {ratio} 倍），已拒绝解压，请转为图片或 CBZ 后导入",
            estimated / (1024 * 1024)
        )));
    }
    Ok(())
}
