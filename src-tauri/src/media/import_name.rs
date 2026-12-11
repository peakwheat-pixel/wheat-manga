//! 压缩包条目名的编码还原（NM-013）。
//! ZIP 条目没有置 UTF-8 标志（bit 11）时，zip 库把名字按 CP437 解码，日文、中文名会变成乱码串；
//! 打包机实际写入的多半是它自己的本地编码（Shift-JIS / GBK），这里拿原始字节按序试解。
//! 已知局限：只用半角片假名的日文名（字节数恰为偶数）会被当成 GBK；Shift-JIS 表外汉字的字节恰好凑成合法 UTF-8 时也不会还原。

/// 没有置 UTF-8 标志的条目名按 UTF-8 → Shift-JIS → GBK 依次试解，都解不出时保持 zip 库的结果
pub(crate) fn decode_archive_entry_name(raw: &[u8], crate_name: &str) -> String {
    try_decode_entry_name(raw).unwrap_or_else(|| {
        crate::logging::log_info("import", "archive_name_encoding", "压缩包内有个条目名无法按 UTF-8 / Shift-JIS / GBK 解码，页名可能仍是乱码");
        crate_name.to_string()
    })
}

/// 同上，但不打日志：按名字查找条目时会对整个压缩包逐条比对，不能在那里刷日志
pub(crate) fn try_decode_entry_name(raw: &[u8]) -> Option<String> {
    if let Ok(text) = std::str::from_utf8(raw) {
        if plausible_utf8(text) {
            return Some(text.to_string());
        }
    }
    // Shift-JIS 严格优先：日文名在 GBK 下几乎总是「合法」的，会解成另一批汉字。
    // 但 CP932 把 0xA1–0xDF 当成半角片假名，而 GB2312 汉字的首字节（B0–F7）和尾字节（A1–FE）大量落在这一段
    // （中 = D6D0、设 = C9E8……），解出来「没有全角假名、却有半角片假名」时，更可能是中文名被误解，这时改用 GBK 的结果
    let shift_jis = decode_with_code_page(raw, 932);
    if let Some(text) = shift_jis.as_ref().filter(|text| !looks_like_misread_gbk(text)) {
        return Some(text.clone());
    }
    if let Some(text) = decode_with_code_page(raw, 936) {
        return Some(text);
    }
    shift_jis
}

/// UTF-8 解码成功也不一定是 UTF-8：Shift-JIS 表外汉字的字节恰好凑成一段合法 UTF-8 时，
/// 解出来的字符常落在撒玛利亚文、蒙古文这类不可能出现在漫画文件名里的区段
fn plausible_utf8(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_ascii()
            || matches!(
                c,
                '\u{00A0}'..='\u{024F}'      // 拉丁字母补充
                    | '\u{2000}'..='\u{206F}' // 常用标点
                    | '\u{3000}'..='\u{30FF}' // CJK 标点与假名
                    | '\u{4E00}'..='\u{9FFF}' // 汉字
                    | '\u{AC00}'..='\u{D7AF}' // 谚文音节
                    | '\u{F900}'..='\u{FAFF}' // 兼容汉字
                    | '\u{FF00}'..='\u{FFEF}' // 全角 ASCII 与半角假名
            )
    })
}

fn is_fullwidth_kana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{309F}' | '\u{30A1}'..='\u{30FF}')
}

fn is_halfwidth_kana(c: char) -> bool {
    matches!(c, '\u{FF61}'..='\u{FF9F}')
}

/// 没有全角假名、却出现半角片假名：GBK 双字节字在 CP932 下的典型样子
fn looks_like_misread_gbk(text: &str) -> bool {
    !text.chars().any(is_fullwidth_kana) && text.chars().any(is_halfwidth_kana)
}

#[cfg(windows)]
const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;

/// 用 Windows 代码页把本地编码的字节解码成 UTF-8；遇到非法序列返回 None
#[cfg(windows)]
pub(super) fn decode_with_code_page(raw: &[u8], code_page: u32) -> Option<String> {
    if raw.is_empty() {
        return Some(String::new());
    }
    // SAFETY: 入参缓冲区与长度一一对应；先询问所需长度，再按该长度写入
    let needed = unsafe { MultiByteToWideChar(code_page, MB_ERR_INVALID_CHARS, raw.as_ptr(), raw.len() as i32, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return None;
    }
    let mut wide = vec![0_u16; needed as usize];
    let written = unsafe {
        MultiByteToWideChar(code_page, MB_ERR_INVALID_CHARS, raw.as_ptr(), raw.len() as i32, wide.as_mut_ptr(), needed)
    };
    if written != needed {
        return None;
    }
    String::from_utf16(&wide).ok()
}

#[cfg(not(windows))]
pub(super) fn decode_with_code_page(_raw: &[u8], _code_page: u32) -> Option<String> {
    None
}

#[cfg(windows)]
extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        flags: u32,
        multi_byte: *const u8,
        multi_byte_len: i32,
        wide_char: *mut u16,
        wide_char_len: i32,
    ) -> i32;
}
