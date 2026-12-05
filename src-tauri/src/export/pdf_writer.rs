//! 逐对象直写 PDF 1.5 文件的轻量流式写入器（避免全卷图像驻留内存）。
//! 默认输出传统交叉引用表（兼容性最好）；对象偏移超过 10 位字段上限后改用 64 位交叉引用流

use std::fs::File;
use std::io::{BufWriter, Write};

use lopdf::{dictionary, Stream};

use crate::error::AppResult;

/// 传统交叉引用表每条记录固定 20 字节，其中偏移字段恰好 10 位
const CLASSIC_XREF_MAX_OFFSET: u64 = 9_999_999_999;
/// 交叉引用流行格式 `/W [1 8 2]`：类型 1 字节 + 8 字节偏移 + 2 字节代数，共 11 字节
const XREF_STREAM_ROW_LEN: usize = 11;

/// Flate 压缩；压不小或失败时原样返回（`是否压缩, 数据`）
pub(crate) fn flate_compress(raw: Vec<u8>) -> (bool, Vec<u8>) {
    let mut s = Stream::new(dictionary! {}, raw.clone());
    if s.compress().is_ok() && !s.content.is_empty() && s.content.len() < raw.len() {
        (true, s.content)
    } else {
        (false, raw)
    }
}

pub(crate) struct PdfStreamWriter {
    out: BufWriter<File>,
    pos: u64,
    offsets: Vec<u64>,
    /// 文件末尾偏移超过该值即改用交叉引用流；默认取传统表的 10 位上限，测试可调低以覆盖该分支
    xref_stream_threshold: u64,
}

impl PdfStreamWriter {
    pub fn create(file: File) -> AppResult<Self> {
        Self::create_with_threshold(file, CLASSIC_XREF_MAX_OFFSET)
    }

    #[cfg(test)]
    pub(crate) fn create_forcing_xref_stream(file: File) -> AppResult<Self> {
        Self::create_with_threshold(file, 0)
    }

    fn create_with_threshold(file: File, xref_stream_threshold: u64) -> AppResult<Self> {
        let mut out = BufWriter::new(file);
        let hdr = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n";
        out.write_all(hdr)?;
        Ok(Self {
            out,
            pos: hdr.len() as u64,
            offsets: vec![0],
            xref_stream_threshold,
        })
    }

    pub fn alloc_id(&mut self) -> u32 {
        let id = self.offsets.len() as u32;
        self.offsets.push(0);
        id
    }

    fn write_raw(&mut self, bytes: &[u8]) -> AppResult<()> {
        self.out.write_all(bytes)?;
        self.pos += bytes.len() as u64;
        Ok(())
    }

    pub fn write_obj(&mut self, id: u32, body: &str) -> AppResult<()> {
        self.offsets[id as usize] = self.pos;
        let head = format!("{id} 0 obj\n{body}\nendobj\n");
        self.write_raw(head.as_bytes())
    }

    pub fn write_stream(&mut self, id: u32, dict_fields: &str, data: &[u8]) -> AppResult<()> {
        self.offsets[id as usize] = self.pos;
        let prefix = if dict_fields.trim().is_empty() {
            format!("{id} 0 obj\n<< /Length {} >>\nstream\n", data.len())
        } else {
            format!("{id} 0 obj\n<< {dict_fields} /Length {} >>\nstream\n", data.len())
        };
        self.write_raw(prefix.as_bytes())?;
        self.write_raw(data)?;
        self.write_raw(b"\nendstream\nendobj\n")
    }

    pub fn finish(self, catalog_id: u32) -> AppResult<()> {
        if self.pos > self.xref_stream_threshold {
            self.finish_xref_stream(catalog_id)
        } else {
            self.finish_classic(catalog_id)
        }
    }

    fn finish_classic(mut self, catalog_id: u32) -> AppResult<()> {
        let xref_pos = self.pos;
        let size = self.offsets.len();
        let mut xref = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for off in self.offsets.iter().skip(1) {
            if *off > CLASSIC_XREF_MAX_OFFSET {
                return Err(crate::error::AppError::Pdf(format!(
                    "PDF 对象偏移 {off} 超出传统交叉引用表的 10 位字段上限"
                )));
            }
            xref.push_str(&format!("{off:010} 00000 n \n"));
        }
        self.write_raw(xref.as_bytes())?;
        let trailer = format!("trailer\n<< /Size {size} /Root {catalog_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n");
        self.write_raw(trailer.as_bytes())?;
        self.out.flush()?;
        Ok(())
    }

    /// 交叉引用流（PDF 1.5）：trailer 信息并入流字典，偏移字段 8 字节，无 10GB 量级上限
    fn finish_xref_stream(mut self, catalog_id: u32) -> AppResult<()> {
        let xref_id = self.alloc_id();
        let xref_pos = self.pos;
        let size = self.offsets.len();
        let mut rows = Vec::with_capacity(size * XREF_STREAM_ROW_LEN);
        for (id, &offset) in self.offsets.iter().enumerate() {
            let entry = match id as u32 {
                0 => (0_u8, 0_u64, 65535_u16),
                other if other == xref_id => (1, xref_pos, 0),
                _ => (1, offset, 0),
            };
            rows.push(entry.0);
            rows.extend_from_slice(&entry.1.to_be_bytes());
            rows.extend_from_slice(&entry.2.to_be_bytes());
        }
        let (flated, data) = flate_compress(rows);
        let filter = if flated { " /Filter /FlateDecode" } else { "" };
        self.write_stream(xref_id, &format!("/Type /XRef /Size {size} /W [1 8 2]{filter} /Root {catalog_id} 0 R"), &data)?;
        self.write_raw(format!("startxref\n{xref_pos}\n%%EOF\n").as_bytes())?;
        self.out.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_xref_rejects_offset_beyond_ten_digit_field() {
        let dir = std::env::temp_dir().join(format!("nmv2-xref-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = File::create(dir.join("over.pdf")).unwrap();
        let mut w = PdfStreamWriter::create(file).unwrap();
        w.alloc_id();
        w.offsets[1] = CLASSIC_XREF_MAX_OFFSET + 1;
        let err = w.finish_classic(0).unwrap_err().to_string();
        assert!(err.contains("10 位字段上限"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
