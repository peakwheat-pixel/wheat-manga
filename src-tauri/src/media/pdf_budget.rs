//! PDF 通道的资源闸门（NM-014）。图片通道有 MAX_PAGE_BYTES 与 128MP 预检，PDF 通道原先没有任何对应限制。
//! lopdf 的 `decompressed_content` 是完整解压后才返回，事后检查拦不住分配，所以只能在解压前按声明值启发式拒绝。

use std::fs;
use std::path::Path;

use lopdf::{Document, ObjectId};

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
/// 一页全部内容流压缩长度的累计上限。单幅位图铺满整页的内容流只有几十字节
/// （`q`、`cm`、`Do`、`Q`），64KB 已是任何正常页面的上百倍
const MAX_CONTENT_COMPRESSED_BYTES: usize = 64 * 1024;
/// 一页内容流解压后的累计长度上限。前置的压缩长度上限已把解压阶段的最坏分配
/// 限制在 64KB × 1032 倍（Deflate 极限）以内；这里再把交给 `Content::decode` 的
/// 字节数压到 1MB，避免「大量单字符操作符」在解析成 `Vec<Operation>` 时放大几十倍占用
const MAX_CONTENT_OUTPUT_BYTES: usize = 1024 * 1024;
/// 一页允许合并的内容流条数。`get_page_contents` 按 `Contents` 数组返回，正常 PDF 远少于这个数
const MAX_CONTENT_STREAMS: usize = 64;
/// 内容流里 `Do` 的次数上限，仅用于在校验中途止损；真正的判定仍是「恰好一次」
pub(crate) const MAX_CONTENT_DRAWS: usize = 16;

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

/// 带输出上限的页面内容流读取，替代 `doc.get_page_content`。
///
/// lopdf 的 `get_page_content` 会把整页内容流完整解压后才返回，解压前后都没有长度上限：
/// 一条极小的 FlateDecode 流就能解出几百 MB，事后检查拦不住分配。lopdf 没有带上限的解压 API，
/// 所以这里先按**压缩长度**设卡：单条流 64KB、整页累计 64KB、段数 64 段。压缩长度有界后，
/// 单条流的解压输出最坏只有 64KB × 1032（Deflate 极限）≈ 66MB，属有界分配；
/// 解压完成后再按累计输出 1MB 上限拒绝，把交给 `Content::decode` 的规模压回正常量级。
pub(crate) fn read_page_content_bounded(doc: &Document, page_id: ObjectId, page_num: u32) -> AppResult<Vec<u8>> {
    let streams = doc.get_page_contents(page_id);
    if streams.len() > MAX_CONTENT_STREAMS {
        return Err(AppError::Validation(format!(
            "PDF 第 {page_num} 页内容流由 {} 段拼接而成（上限 {MAX_CONTENT_STREAMS} 段），非单幅位图 PDF，请转为图片或 CBZ 后导入",
            streams.len()
        )));
    }
    // 先把所有流的压缩长度加起来：这一步决定了后面解压的最坏分配规模
    let mut compressed_total = 0usize;
    for stream_id in &streams {
        if let Ok(stream) = doc.get_object(*stream_id).and_then(|o| o.as_stream()) {
            compressed_total = compressed_total.saturating_add(stream.content.len());
        }
    }
    if compressed_total > MAX_CONTENT_COMPRESSED_BYTES {
        return Err(content_too_large(page_num, compressed_total));
    }

    let mut out: Vec<u8> = Vec::new();
    for stream_id in streams {
        let Ok(stream) = doc.get_object(stream_id).and_then(|o| o.as_stream()) else {
            continue;
        };
        // 解压失败时与 lopdf 的处理一致：退回原始内容
        let chunk = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
        if out.len().saturating_add(chunk.len()) > MAX_CONTENT_OUTPUT_BYTES {
            return Err(content_too_large(page_num, compressed_total));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn content_too_large(page_num: u32, compressed_len: usize) -> AppError {
    AppError::Validation(format!(
        "PDF 第 {page_num} 页内容流疑似解压炸弹（压缩长度 {compressed_len} 字节，解压后超出 {}KB 上限），已拒绝解压，请转为图片或 CBZ 后导入",
        MAX_CONTENT_OUTPUT_BYTES / 1024
    ))
}
