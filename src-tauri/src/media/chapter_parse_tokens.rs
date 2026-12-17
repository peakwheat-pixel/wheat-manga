//! 章节名数字、中文数字与卷/话/番外关键字提取辅助函数（零外部正则依赖）。

pub(crate) fn is_wrapper_segment(seg: &str) -> bool {
    matches!(
        seg.trim().to_ascii_lowercase().as_str(),
        "raw" | "raws" | "image" | "images" | "img" | "imgs" | "scan" | "scans"
            | "page" | "pages" | "pic" | "pics" | "manga" | "comic" | "comics"
            | "webp" | "jpg" | "jpeg" | "png" | "图" | "原图" | "生肉" | "汉化" | "图片"
    )
}

pub(crate) fn parse_cn_uint(s: &str) -> Option<u32> {
    let chars: Vec<char> = s.trim().chars().collect();
    if chars.is_empty() {
        return None;
    }
    let digit = |c: char| -> Option<u32> {
        match c {
            '零' | '〇' => Some(0),
            '一' | '壹' => Some(1),
            '二' | '两' | '兩' | '贰' => Some(2),
            '三' | '叁' => Some(3),
            '四' | '肆' => Some(4),
            '五' | '伍' => Some(5),
            '六' | '陆' => Some(6),
            '七' | '柒' => Some(7),
            '八' | '捌' => Some(8),
            '九' | '玖' => Some(9),
            _ => None,
        }
    };
    let (mut total, mut cur) = (0u32, 0u32);
    let mut saw_unit = false;
    for &c in &chars {
        if let Some(d) = digit(c) {
            cur = d;
        } else if c == '十' || c == '拾' {
            saw_unit = true;
            total = total.checked_add(if cur == 0 { 10 } else { cur * 10 })?;
            cur = 0;
        } else if c == '百' || c == '佰' {
            saw_unit = true;
            total = total.checked_add(if cur == 0 { 100 } else { cur * 100 })?;
            cur = 0;
        } else {
            return None;
        }
    }
    if !saw_unit && chars.len() > 1 {
        // 连续数字写法如 "一二" -> 12
        let mut acc = 0u32;
        for &c in &chars {
            acc = acc.checked_mul(10)?.checked_add(digit(c)?)?;
        }
        return Some(acc);
    }
    Some(total.saturating_add(cur))
}

fn is_cn_num_char(c: char) -> bool {
    matches!(c, '零' | '〇' | '一' | '二' | '两' | '兩' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百')
}

/// 从 `s[pos..]` 起始位置解析阿拉伯小数或整数（允许跳过空白与 `.` / `_` / `-` / `:`）
pub(crate) fn scan_number_at(s: &str, mut pos: usize, allow_cn: bool) -> Option<((u32, Option<u32>), usize)> {
    while let Some(c) = s[pos..].chars().next() {
        if c.is_whitespace() || matches!(c, '.' | ':' | '：' | '-' | '_') {
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    let rest = &s[pos..];
    let digit_end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    if digit_end > 0 {
        let main = rest[..digit_end].parse::<u32>().ok()?;
        let mut end = pos + digit_end;
        let mut sub = None;
        if let Some(after_dot) = s[end..].strip_prefix('.') {
            let sub_end = after_dot.find(|c: char| !c.is_ascii_digit()).unwrap_or(after_dot.len());
            if sub_end > 0 && sub_end <= 3 {
                let sv = after_dot[..sub_end].trim_end_matches('0');
                if !sv.is_empty() {
                    sub = sv.parse::<u32>().ok();
                }
                end += 1 + sub_end;
            }
        }
        return Some(((main, sub), end));
    }
    if allow_cn {
        let cn_end = rest.find(|c: char| !is_cn_num_char(c)).unwrap_or(rest.len());
        if cn_end > 0 {
            let main = parse_cn_uint(&rest[..cn_end])?;
            return Some(((main, None), pos + cn_end));
        }
    }
    None
}

fn ascii_left_ok(s: &str, idx: usize) -> bool {
    !s[..idx].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric())
}

fn ascii_right_ok(s: &str, idx: usize) -> bool {
    !s[idx..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

pub(crate) fn has_extra_keyword(s: &str) -> bool {
    const CJK: &[&str] = &[
        "番外", "外传", "外伝", "特别篇", "特別編", "特典", "附录", "附錄", "后记", "後記",
        "おまけ", "외전", "특별편", "번외", "序章", "终章", "終章", "彩蛋", "短篇",
    ];
    if CJK.iter().any(|k| s.contains(k)) {
        return true;
    }
    let low = s.to_ascii_lowercase();
    const EN: &[&str] = &[
        "side story", "side-story", "extra", "special", "omake", "bonus",
        "epilogue", "prologue", "afterword", "oneshot", "one-shot", "ova", "oad", "ex", "sp",
    ];
    EN.iter().any(|k| {
        let mut off = 0;
        while let Some(rel) = low[off..].find(k) {
            let st = off + rel;
            let ed = st + k.len();
            if ascii_left_ok(&low, st) && ascii_right_ok(&low, ed) {
                return true;
            }
            off = st + 1;
        }
        false
    })
}

/// 匹配形如 `<prefix><num><optional suffix>` 的英文关键词（大小写不敏感、左边界要求非字母数字）
pub(crate) fn find_en_labeled_num(s: &str, prefixes: &[&str]) -> Option<((u32, Option<u32>), (usize, usize))> {
    let low = s.to_ascii_lowercase();
    for pref in prefixes {
        let mut off = 0;
        while let Some(rel) = low[off..].find(pref) {
            let st = off + rel;
            let after = st + pref.len();
            let left_ok = pref.chars().next().is_some_and(|c| !c.is_ascii_alphanumeric()) || ascii_left_ok(&low, st);
            if left_ok {
                // 避免把单词前缀（如 "chapter" 被 "ch" 抢匹配或 "value" 被 "v" 抢匹配）误切
                let next_c = low[after..].chars().next();
                if !next_c.is_some_and(|c| c.is_ascii_alphabetic()) {
                    if let Some((num, end)) = scan_number_at(s, after, false) {
                        if ascii_right_ok(s, end) {
                            return Some((num, (st, end)));
                        }
                    }
                }
            }
            off = st + 1;
        }
    }
    None
}

/// 匹配 CJK/韩文带后缀的数字：`第 12 话`、`제 3 화`、`12话`、`第十二卷`
pub(crate) fn find_cjk_labeled_num(
    s: &str,
    prefixes: &[char],
    suffixes: &[char],
) -> Option<((u32, Option<u32>), (usize, usize))> {
    for (idx, c) in s.char_indices() {
        if prefixes.contains(&c) {
            if let Some((num, num_end)) = scan_number_at(s, idx + c.len_utf8(), true) {
                let tail = s[num_end..].trim_start();
                if let Some(suf) = tail.chars().next().filter(|ch| suffixes.contains(ch)) {
                    let suf_end = num_end + (s[num_end..].len() - tail.len()) + suf.len_utf8();
                    return Some((num, (idx, suf_end)));
                }
            }
        }
    }
    // 无前缀但紧跟后缀，如 `12话`、`10화`、`3巻`
    let mut i = 0;
    while i < s.len() {
        let c = s[i..].chars().next()?;
        if c.is_ascii_digit() && ascii_left_ok(s, i) {
            if let Some((num, num_end)) = scan_number_at(s, i, false) {
                let tail = s[num_end..].trim_start();
                if let Some(suf) = tail.chars().next().filter(|ch| suffixes.contains(ch)) {
                    let suf_end = num_end + (s[num_end..].len() - tail.len()) + suf.len_utf8();
                    return Some((num, (i, suf_end)));
                }
                i = num_end;
                continue;
            }
        }
        i += c.len_utf8();
    }
    None
}

/// 剥离外围标签括号，供纯数字兜底提取与副标题清理
pub(crate) fn strip_bracket_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        if matches!(c, '[' | '(' | '【' | '（') {
            depth += 1;
            out.push(' ');
        } else if matches!(c, ']' | ')' | '】' | '）') {
            depth = depth.saturating_sub(1);
            out.push(' ');
        } else if depth == 0 {
            out.push(c);
        }
    }
    out
}

/// 提取裸数字（忽略 1080p/4k 分辨率与 2024 年份等干扰项）
pub(crate) fn find_bare_number(s: &str) -> Option<((u32, Option<u32>), (usize, usize))> {
    let scan_in = |text: &str| -> Option<((u32, Option<u32>), (usize, usize))> {
        let mut cands = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let c = text[i..].chars().next()?;
            if c.is_ascii_digit() && ascii_left_ok(text, i) {
                if let Some(((m, sub), end)) = scan_number_at(text, i, false) {
                    let next = text[end..].chars().next().map(|ch| ch.to_ascii_lowercase());
                    let is_res = matches!(next, Some('p' | 'k' | 'x'));
                    if !is_res && ascii_right_ok(text, end) {
                        cands.push(((m, sub), (i, end)));
                    }
                    i = end;
                    continue;
                }
            }
            i += c.len_utf8();
        }
        let non_year = cands.iter().find(|((m, sub), _)| sub.is_some() || !(1990..=2035).contains(m));
        non_year.or_else(|| cands.first()).copied()
    };
    let stripped = strip_bracket_tags(s);
    if !stripped.trim().is_empty() {
        if let Some(hit) = scan_in(&stripped) {
            return Some(hit);
        }
    }
    scan_in(s)
}
