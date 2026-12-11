use image::codecs::jpeg::JpegEncoder;
use image::RgbImage;

use crate::error::{AppError, AppResult};

pub fn encode_utf16be_hex(ch: char) -> String {
    let mut units = [0_u16; 2];
    let slice = ch.encode_utf16(&mut units);
    let mut s = String::with_capacity(slice.len() * 4);
    for u in slice {
        s.push_str(&format!("{u:04X}"));
    }
    s
}

pub fn build_tounicode_cmap(entries: &[(u16, char)]) -> Vec<u8> {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n\
         <0000> <FFFF>\n\
         endcodespacerange\n",
    );
    for chunk in entries.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for &(cid, ch) in chunk {
            out.push_str(&format!("<{cid:04X}> <{}>\n", encode_utf16be_hex(ch)));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out.into_bytes()
}

pub fn ensure_rgb_jpeg(bytes: &[u8]) -> AppResult<(u32, u32, Vec<u8>)> {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        if let Ok(dim) = imagesize::blob_size(bytes) {
            return Ok((dim.width as u32, dim.height as u32, bytes.to_vec()));
        }
    }
    let dyn_img = crate::media::image_limits::decode_bounded(bytes)
        .map_err(|e| AppError::Pdf(format!("解析导出图片失败: {e}")))?;
    let rgb = if dyn_img.color().has_alpha() {
        let rgba = dyn_img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        let mut flat = vec![255_u8; (w as usize) * (h as usize) * 3];
        for (i, px) in rgba.pixels().enumerate() {
            let a = px[3] as u16;
            let inv = 255 - a;
            flat[i * 3] = ((px[0] as u16 * a + 255 * inv) / 255) as u8;
            flat[i * 3 + 1] = ((px[1] as u16 * a + 255 * inv) / 255) as u8;
            flat[i * 3 + 2] = ((px[2] as u16 * a + 255 * inv) / 255) as u8;
        }
        RgbImage::from_raw(w, h, flat).ok_or_else(|| AppError::Pdf("白底合成 RGBA 失败".to_string()))?
    } else {
        dyn_img.to_rgb8()
    };
    let (w, h) = (rgb.width(), rgb.height());
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, 92);
    rgb.write_with_encoder(encoder)
        .map_err(|e| AppError::Pdf(format!("重编码 PDF JPEG 图像失败: {e}")))?;
    Ok((w, h, out))
}

/// 生成显式 /CIDToGIDMap 流（大端 u16 数组），确保每个 CID 映射至合法 GID
pub fn build_cid_to_gid_map(max_cid: u16) -> Vec<u8> {
    let count = max_cid as usize + 1;
    let mut out = Vec::with_capacity(count * 2);
    for cid in 0..=max_cid {
        out.extend_from_slice(&cid.to_be_bytes());
    }
    out
}

fn push_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn table_checksum(data: &[u8]) -> u32 {
    let mut sum = 0_u32;
    let mut i = 0;
    while i < data.len() {
        let mut word = [0_u8; 4];
        let take = (data.len() - i).min(4);
        word[..take].copy_from_slice(&data[i..i + take]);
        sum = sum.wrapping_add(u32::from_be_bytes(word));
        i += 4;
    }
    sum
}

/// 纯 Rust 构造最小合规 TrueType 字体程序（OS/2 v1 86 字节 + 全量 GID 覆盖，防越界）
pub fn build_minimal_ttf(num_glyphs: u16) -> Vec<u8> {
    let n_glyphs = num_glyphs.max(1);
    let head = {
        let mut t = vec![0_u8; 54];
        t[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        t[4..8].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        t[12..16].copy_from_slice(&0x5F0F_3CF5_u32.to_be_bytes());
        t[16..18].copy_from_slice(&0x000B_u16.to_be_bytes());
        t[18..20].copy_from_slice(&1000_u16.to_be_bytes());
        t[40..42].copy_from_slice(&1000_i16.to_be_bytes());
        t[42..44].copy_from_slice(&880_i16.to_be_bytes());
        t[46..48].copy_from_slice(&8_u16.to_be_bytes());
        t[50..52].copy_from_slice(&1_i16.to_be_bytes());
        t
    };
    let hhea = {
        let mut t = vec![0_u8; 36];
        t[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        t[4..6].copy_from_slice(&880_i16.to_be_bytes());
        t[6..8].copy_from_slice(&(-120_i16).to_be_bytes());
        t[10..12].copy_from_slice(&1000_u16.to_be_bytes());
        t[16..18].copy_from_slice(&1000_i16.to_be_bytes());
        t[18..20].copy_from_slice(&1_u16.to_be_bytes());
        t[34..36].copy_from_slice(&1_u16.to_be_bytes());
        t
    };
    let maxp = {
        let mut t = vec![0_u8; 32];
        t[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        t[4..6].copy_from_slice(&n_glyphs.to_be_bytes());
        t[6..8].copy_from_slice(&4_u16.to_be_bytes());
        t[8..10].copy_from_slice(&1_u16.to_be_bytes());
        t[14..16].copy_from_slice(&2_u16.to_be_bytes());
        t[24..26].copy_from_slice(&64_u16.to_be_bytes());
        t
    };
    let hmtx = {
        let mut t = Vec::with_capacity(4 + (n_glyphs as usize - 1) * 2);
        push_u16(&mut t, 1000);
        push_u16(&mut t, 0);
        t.resize(4 + (n_glyphs as usize - 1) * 2, 0);
        t
    };
    // PDFium 会跳过没有有效轮廓的字形。每个 CID 使用同一矩形的独立记录，
    // PDF 的 3 Tr 保持不可见，ToUnicode 提供真实文字。长 loca 支持整卷字符集。
    // 一个顺时针轮廓，四点 (0,0),(0,880),(1000,880),(1000,0)。
    let glyph: [u8; 24] = [
        0,1, 0,0, 0,0, 3,232, 3,112, 0,3, 0,0,
        0x31,0x11,0x21,0x11, 3,232, 3,112, 0xfc,0x90,
    ];
    let glyf = glyph.repeat(n_glyphs as usize);
    let mut loca = Vec::new();
    for gid in 0..=u32::from(n_glyphs) {
        push_u32(&mut loca, gid * glyph.len() as u32);
    }
    let cmap = {
        let mut t = Vec::new();
        for v in [0_u16, 1, 3, 1] { push_u16(&mut t, v); }
        push_u32(&mut t, 12);
        for v in [4_u16, 24, 0, 2, 2, 0, 0, 0xFFFF, 0, 0xFFFF, 1, 0] { push_u16(&mut t, v); }
        t
    };
    let os2 = {
        let mut t = vec![0_u8; 86];
        t[0..2].copy_from_slice(&1_u16.to_be_bytes());
        t[2..4].copy_from_slice(&1000_i16.to_be_bytes());
        t[4..6].copy_from_slice(&400_u16.to_be_bytes());
        t[6..8].copy_from_slice(&5_u16.to_be_bytes());
        t[58..62].copy_from_slice(b"NMV2");
        t[62..64].copy_from_slice(&0x0040_u16.to_be_bytes());
        t[64..66].copy_from_slice(&0x0020_u16.to_be_bytes());
        t[66..68].copy_from_slice(&0xFFFF_u16.to_be_bytes());
        t[68..70].copy_from_slice(&880_i16.to_be_bytes());
        t[70..72].copy_from_slice(&(-120_i16).to_be_bytes());
        t[74..76].copy_from_slice(&880_u16.to_be_bytes());
        t[76..78].copy_from_slice(&120_u16.to_be_bytes());
        t[78..82].copy_from_slice(&0x001E_0001_u32.to_be_bytes());
        t
    };
    // Windows 平台 (3, 1, en-US) 的 UTF-16BE 最小名称记录：族名 / 全名 / PostScript 名
    let name = {
        let strings = [(1_u16, "NM Searchable CJK"), (4, "NM Searchable CJK"), (6, "NMSearchableCJK")];
        let mut t = vec![0_u8; 6 + 12 * strings.len()];
        let storage_offset = t.len() as u16;
        t[2..4].copy_from_slice(&(strings.len() as u16).to_be_bytes());
        t[4..6].copy_from_slice(&storage_offset.to_be_bytes());
        for (idx, (name_id, text)) in strings.iter().enumerate() {
            let units: Vec<u16> = text.encode_utf16().collect();
            let rec = 6 + idx * 12;
            // 规范：offset 相对字符串存储区起始（即 stringOffset 处），而非相对表起始
            let offset = t.len() as u16 - storage_offset;
            t[rec..rec + 2].copy_from_slice(&3_u16.to_be_bytes());
            t[rec + 2..rec + 4].copy_from_slice(&1_u16.to_be_bytes());
            t[rec + 4..rec + 6].copy_from_slice(&0x0409_u16.to_be_bytes());
            t[rec + 6..rec + 8].copy_from_slice(&name_id.to_be_bytes());
            t[rec + 8..rec + 10].copy_from_slice(&((units.len() * 2) as u16).to_be_bytes());
            t[rec + 10..rec + 12].copy_from_slice(&offset.to_be_bytes());
            for unit in units {
                t.extend_from_slice(&unit.to_be_bytes());
            }
        }
        t
    };
    let post = {
        let mut t = vec![0_u8; 32];
        t[0..4].copy_from_slice(&0x0003_0000_u32.to_be_bytes());
        t
    };

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", os2), (*b"cmap", cmap), (*b"glyf", glyf), (*b"head", head),
        (*b"hhea", hhea), (*b"hmtx", hmtx), (*b"loca", loca), (*b"maxp", maxp),
        (*b"name", name), (*b"post", post),
    ];
    tables.sort_by(|a, b| a.0.cmp(&b.0));

    let n = tables.len() as u16;
    let mut font = Vec::with_capacity(1024 + n_glyphs as usize * 4);
    push_u32(&mut font, 0x0001_0000);
    push_u16(&mut font, n);
    push_u16(&mut font, 128);
    push_u16(&mut font, 3);
    push_u16(&mut font, 32);

    let mut offset = 12 + (n as usize) * 16;
    let mut head_offset = 0usize;
    for (tag, data) in &tables {
        if tag == b"head" { head_offset = offset; }
        font.extend_from_slice(tag);
        push_u32(&mut font, table_checksum(data));
        push_u32(&mut font, offset as u32);
        push_u32(&mut font, data.len() as u32);
        offset += (data.len() + 3) & !3;
    }
    for (_tag, data) in tables {
        font.extend_from_slice(&data);
        while font.len() % 4 != 0 { font.push(0); }
    }
    let adj = 0xB1B0_AFBA_u32.wrapping_sub(table_checksum(&font));
    font[head_offset + 8..head_offset + 12].copy_from_slice(&adj.to_be_bytes());
    font
}
