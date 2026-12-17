//! CBZ 标准元数据 `ComicInfo.xml` 读取与序列化（兼容 Komga / Kavita / Mihon / YACReader）

use rusqlite::params;

use crate::db::DbManager;
use crate::error::AppResult;

#[derive(Debug, Clone, Default)]
pub(crate) struct ExportBookMeta {
    pub(crate) series: String,
    pub(crate) summary: String,
    pub(crate) read_direction: String,
    pub(crate) is_webtoon: bool,
}

/// 在导出会话创建时一次性读取书籍元数据，供 CBZ 封装写入 `ComicInfo.xml`
pub(crate) fn load_export_book_meta(db: &DbManager, book_id: &str) -> AppResult<ExportBookMeta> {
    db.read(|conn| {
        let row: Option<(String, String, String, Option<String>)> = conn
            .query_row(
                "SELECT COALESCE(NULLIF(TRIM(bt.chinese_title), ''), b.title), \
                        b.description, b.language_hint, rs.read_direction \
                 FROM books b \
                 LEFT JOIN book_titles bt ON bt.book_id = b.id \
                 LEFT JOIN reading_state rs ON rs.book_id = b.id \
                 WHERE b.id = ?1",
                params![book_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok();
        let has_webtoon: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pages WHERE book_id = ?1 AND is_trashed = 0 AND is_webtoon_strip = 1)",
                params![book_id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            != 0;
        let Some((series, summary, lang, rs_dir)) = row else {
            return Ok(ExportBookMeta::default());
        };
        let read_direction = rs_dir.unwrap_or_else(|| match lang.as_str() {
            "ko" => "webtoon".to_string(),
            "en" => "ltr".to_string(),
            _ => "rtl".to_string(),
        });
        let is_webtoon = read_direction == "webtoon" || has_webtoon;
        Ok(ExportBookMeta {
            series,
            summary,
            read_direction,
            is_webtoon,
        })
    })
}

/// 转义 XML 1.0 文本内容并剔除非法控制字符，防止特殊书名或简介破坏解析
pub(crate) fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(ch),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// 生成单个 CBZ 归档内的 `ComicInfo.xml`（UTF-8 无 BOM）
pub(crate) fn build_comic_info_xml(
    meta: &ExportBookMeta,
    title: &str,
    chapter_number: Option<usize>,
    page_count: usize,
    include_text: bool,
) -> String {
    let series = if meta.series.trim().is_empty() { title } else { meta.series.as_str() };
    let effective_title = if title.trim().is_empty() { series } else { title };
    let manga_tag = if meta.read_direction == "rtl" && !meta.is_webtoon {
        "YesAndRightToLeft"
    } else {
        "No"
    };

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ComicInfo xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n",
    );
    xml.push_str(&format!("  <Title>{}</Title>\n", xml_escape(effective_title.trim())));
    xml.push_str(&format!("  <Series>{}</Series>\n", xml_escape(series.trim())));
    if let Some(num) = chapter_number {
        xml.push_str(&format!("  <Number>{num}</Number>\n"));
    }
    if !meta.summary.trim().is_empty() {
        xml.push_str(&format!("  <Summary>{}</Summary>\n", xml_escape(meta.summary.trim())));
    }
    xml.push_str(&format!("  <PageCount>{page_count}</PageCount>\n"));
    if include_text {
        xml.push_str("  <LanguageISO>zh</LanguageISO>\n");
    }
    if meta.is_webtoon {
        xml.push_str("  <Format>Webtoon</Format>\n");
    }
    xml.push_str(&format!("  <Manga>{manga_tag}</Manga>\n"));
    xml.push_str("  <Notes>Exported by wheat-translator</Notes>\n");
    xml.push_str("</ComicInfo>\n");
    xml
}
