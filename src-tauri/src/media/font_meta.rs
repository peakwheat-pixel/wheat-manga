use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const INITIAL_HEADER_BYTES: usize = 16 * 1024;
const MAX_TABLE_DIR_BYTES: usize = 256 * 1024;
const MAX_NAME_TABLE_BYTES: usize = 512 * 1024;

fn be_u16(b: &[u8], off: usize) -> Option<u16> {
    let slice = b.get(off..off + 2)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn be_u32(b: &[u8], off: usize) -> Option<u32> {
    let slice = b.get(off..off + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_utf16_be(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 || bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    let s = String::from_utf16(&units).ok()?;
    let trimmed = s.replace('\0', "").trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn sfnt_offset(buf: &[u8]) -> Option<usize> {
    let tag = buf.get(0..4)?;
    if tag == b"ttcf" {
        let num_fonts = be_u32(buf, 8)? as usize;
        if num_fonts == 0 {
            return None;
        }
        return Some(be_u32(buf, 12)? as usize);
    }
    if tag == [0x00, 0x01, 0x00, 0x00] || tag == b"OTTO" || tag == b"true" {
        return Some(0);
    }
    None
}

fn find_name_table_range(buf: &[u8]) -> Option<(usize, usize)> {
    let base = sfnt_offset(buf)?;
    let num_tables = be_u16(buf, base + 4)? as usize;
    for i in 0..num_tables {
        let rec = base + 12 + i * 16;
        if buf.get(rec..rec + 4)? == b"name" {
            let off = be_u32(buf, rec + 8)? as usize;
            let len = be_u32(buf, rec + 12)? as usize;
            return Some((off, len));
        }
    }
    None
}

fn parse_name_table(table: &[u8]) -> Option<String> {
    let count = be_u16(table, 2)? as usize;
    let str_off = be_u16(table, 4)? as usize;

    let mut candidates: Vec<(i32, String)> = Vec::new();
    for i in 0..count {
        let rec = 6 + i * 12;
        if rec + 12 > table.len() {
            break;
        }
        let pid = be_u16(table, rec)?;
        let eid = be_u16(table, rec + 2)?;
        let lid = be_u16(table, rec + 4)?;
        let nid = be_u16(table, rec + 6)?;
        let len = be_u16(table, rec + 8)? as usize;
        let off = str_off + be_u16(table, rec + 10)? as usize;
        if nid != 1 && nid != 16 {
            continue;
        }
        let Some(raw) = table.get(off..off.saturating_add(len)) else {
            continue;
        };
        let text = if pid == 3 && (eid == 1 || eid == 10) || pid == 0 {
            decode_utf16_be(raw)
        } else if pid == 1 && eid == 0 {
            let s = String::from_utf8_lossy(raw).replace('\0', "").trim().to_string();
            (!s.is_empty()).then_some(s)
        } else {
            None
        };
        let Some(name) = text else { continue };
        let mut score = if nid == 16 { 20 } else { 10 };
        if pid == 3 {
            score += 30;
            if lid == 0x0804 {
                score += 12;
            } else if lid == 0x0409 {
                score += 10;
            } else if lid == 0x0404 || lid == 0x0411 {
                score += 6;
            }
        } else if pid == 0 {
            score += 15;
        }
        candidates.push((score, name));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, s)| s)
}

/// 从字节切片中读取 OpenType/TrueType `name` 表的字体家族名（优先 nameID=16，其次 nameID=1）
pub fn parse_font_family_from_bytes(buf: &[u8]) -> Option<String> {
    let (table_off, name_len) = find_name_table_range(buf)?;
    let table = buf.get(table_off..table_off.saturating_add(name_len).min(buf.len()))?;
    parse_name_table(table)
}

/// 读取磁盘字体文件的真实字体家族名（先读头部表目录定位 `name` 表，再按偏移读取，兼容大字体文件）
pub fn read_font_family_name(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut header = vec![0u8; INITIAL_HEADER_BYTES];
    let n = file.read(&mut header).ok()?;
    header.truncate(n);

    let base = sfnt_offset(&header)?;
    let need_dir_bytes = if let Some(num_tables) = be_u16(&header, base + 4) {
        base + 12 + (num_tables as usize) * 16
    } else {
        base + 12
    };
    if need_dir_bytes > header.len() && need_dir_bytes <= MAX_TABLE_DIR_BYTES {
        file.seek(SeekFrom::Start(0)).ok()?;
        header.resize(need_dir_bytes, 0);
        let read_dir = file.read(&mut header).ok()?;
        header.truncate(read_dir);
    }

    let (name_off, name_len) = find_name_table_range(&header)?;
    if name_len < 6 || name_len > MAX_NAME_TABLE_BYTES {
        return None;
    }
    if let Some(end) = name_off.checked_add(name_len) {
        if end <= header.len() {
            return parse_name_table(&header[name_off..end]);
        }
    }

    file.seek(SeekFrom::Start(name_off as u64)).ok()?;
    let mut table = Vec::with_capacity(name_len.min(64 * 1024));
    file.take(name_len as u64).read_to_end(&mut table).ok()?;
    parse_name_table(&table)
}
