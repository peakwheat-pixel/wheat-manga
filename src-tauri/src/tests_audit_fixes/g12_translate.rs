//! G12 审核修复回归：错误日志不含翻译原文（NM-031）、术语写库失败不再被吞掉（NM-027）、
//! 术语采样受总字符上限约束（NM-028）、布尔值不得当作译文（NM-030）

use std::fs;

use serde_json::json;

use crate::ai::glossary::{parse_extracted_terms, persist_extracted_terms, sample_lines_evenly, MAX_SAMPLE_CHARS};
use crate::ai::translate::TranslateBubbleInput;
use crate::ai::translate_parse::{parse_translation_json, parse_translation_json_detailed};
use crate::db::models_pipeline::GlossaryTermItem;
use crate::error::AppError;

use super::LogDirGuard;

fn bubble(index: usize, source_text: &str) -> TranslateBubbleInput {
    TranslateBubbleInput { id: format!("b{index}"), index, source_text: source_text.into() }
}

fn existing_term(source_term: &str) -> GlossaryTermItem {
    GlossaryTermItem {
        id: "t".into(),
        book_id: Some("book-1".into()),
        source_term: source_term.into(),
        target_term: String::new(),
        is_do_not_translate: false,
        note: None,
        updated_at: String::new(),
    }
}

fn char_total(lines: &[String]) -> usize {
    lines.iter().map(|l| l.chars().count()).sum()
}

#[test]
fn error_log_omits_translation_text() {
    let _lock = crate::tests::LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let logs = LogDirGuard::new("fix-g12-log-omit");
    let bubbles = [bubble(0, "漫画原文标记甲_MANGA_SRC"), bubble(1, "漫画原文标记乙_MANGA_SRC")];
    // 模型返回了合法 JSON，但没有任何一个序号对得上：走「空翻译匹配」分支
    let raw = r#"{"99": "模型译文标记丙_MANGA_DST"}"#;

    let err = parse_translation_json_detailed(raw, &bubbles).err().expect("没有匹配译文时必须报错");
    assert!(err.to_string().contains("模型未返回任何有效译文"), "{err}");

    let jsonl = fs::read_to_string(logs.dir.join("errors.jsonl")).expect("应生成 errors.jsonl");
    let row = jsonl
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|r| r["stage"] == "empty_translation_match")
        .unwrap_or_else(|| panic!("errors.jsonl 中应有 empty_translation_match 记录: {jsonl}"));
    assert_eq!(row["context"]["raw_len"], json!(raw.chars().count()));
    let ctx = row["context"].as_object().expect("context 应为对象");
    assert!(ctx.keys().all(|k| k == "expected_bubbles" || k == "raw_len"), "只应记录数量与长度: {ctx:?}");
    assert!(!jsonl.contains("模型译文标记丙_MANGA_DST"), "日志不得包含模型返回的译文");
    assert!(!jsonl.contains("漫画原文标记"), "日志不得包含漫画原文");
}

#[test]
fn bool_translation_is_rejected() {
    let _lock = crate::tests::LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _logs = LogDirGuard::new("fix-g12-bool");
    let bubbles = [bubble(0, "s0"), bubble(1, "s1")];

    let detail = parse_translation_json_detailed(r#"{"0": true, "1": "好"}"#, &bubbles).unwrap();
    assert_eq!(detail.translations.get("b0"), None, "布尔值不得被当作译文");
    assert_eq!(detail.missing_indices, vec![0], "布尔值条目应按缺失处理，进入修复链");
    assert_eq!(detail.translations["b1"], "好");

    // 整页只有布尔值：没有有效译文，判为失败而不是写入 true / false
    for raw in [r#"{"0": true}"#, r#"{"0": false}"#] {
        let err = parse_translation_json_detailed(raw, &bubbles[..1]).err().expect("全是布尔值时必须报错");
        assert!(err.to_string().contains("模型未返回任何有效译文"), "{err}");
    }

    // 数字保留：拟声词可能就是数字，交由人工确认
    let num = parse_translation_json_detailed(r#"{"0": 5}"#, &bubbles[..1]).unwrap();
    assert_eq!(num.translations["b0"], "5");
    assert!(num.missing_indices.is_empty());
}

#[test]
fn glossary_extract_reports_failed_upserts() {
    let parsed = parse_extracted_terms(
        r#"[{"source_term":" 山田 ","target_term":"Yamada","note":"人名"},{"source_term":"  ","target_term":"x"},{"source_term":"東京","target_term":"Tokyo"}]"#,
    )
    .unwrap();
    assert_eq!(parsed.len(), 3);

    // 第二条写入失败：调用方必须拿到错误，而不是显示提取成功
    let mut attempted = Vec::new();
    let err = persist_extracted_terms("book-1", &[], &parsed, |input| {
        attempted.push(input.source_term.clone());
        if attempted.len() == 2 { Err(AppError::Channel("injected write failure".into())) } else { Ok(()) }
    })
    .err()
    .expect("术语写库失败时必须返回错误");
    assert!(err.to_string().contains("injected write failure"), "{err}");
    assert_eq!(attempted, vec!["山田", "東京"], "空的 source_term 不写，其余逐条尝试");

    // 全部成功时返回新写入的条数；已存在的术语跳过
    let mut written = Vec::new();
    let saved = persist_extracted_terms("book-1", &[existing_term("山田")], &parsed, |input| {
        written.push((input.book_id.clone(), input.source_term.clone(), input.note.clone()));
        Ok(())
    })
    .unwrap();
    assert_eq!(saved, 1);
    assert_eq!(written, vec![(Some("book-1".to_string()), "東京".to_string(), Some("auto".to_string()))]);
}

#[test]
fn glossary_sampling_respects_char_budget() {
    // 240 行、每行 2000 字符：总字符必须不超过上限
    let long: Vec<String> = (0..240).map(|i| format!("{i:04}{}", "字".repeat(1996))).collect();
    let picked = sample_lines_evenly(&[long], 240);
    assert!(char_total(&picked) <= MAX_SAMPLE_CHARS, "总字符 {} 超过上限 {}", char_total(&picked), MAX_SAMPLE_CHARS);
    assert!(picked.len() >= 2);
    // 仍是均匀采样：从第 0 行起等距取到后段，而不是只保留开头几行
    let positions: Vec<usize> = picked.iter().map(|l| l[..4].parse::<usize>().unwrap()).collect();
    assert_eq!(positions.first(), Some(&0));
    assert!(positions.last().is_some_and(|p| *p >= 200), "采样应覆盖到后段: {positions:?}");
    assert!(positions.windows(2).all(|w| w[1] > w[0]), "采样位置应严格递增: {positions:?}");

    // 总字符不超上限时，结果与改动前一致
    let short: Vec<String> = (0..500).map(|i| format!("line{i}")).collect();
    let by_lines = sample_lines_evenly(&[short.clone()], 100);
    assert_eq!(by_lines.len(), 100);
    assert_eq!(by_lines[0], "line0");
    assert_eq!(by_lines.last().unwrap(), "line495");
    assert_eq!(sample_lines_evenly(&[short.clone()], 1000), short);
    assert!(sample_lines_evenly(&[], 100).is_empty());

    // 单行就超过上限：按字符截断该行，不切坏多字节字符
    let one = vec!["汉".repeat(MAX_SAMPLE_CHARS + 300)];
    let cut = sample_lines_evenly(&[one], 240);
    assert_eq!(cut.len(), 1);
    assert_eq!(cut[0].chars().count(), MAX_SAMPLE_CHARS);
}

/// 解析失败日志里的响应预览只保留开头 200 个字符并另记完整长度：再长的畸形响应也不会把日志撑大
#[test]
fn parse_failure_log_keeps_only_short_response_preview() {
    let _lock = crate::tests::LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let logs = LogDirGuard::new("fix-d1-preview");
    let tail = "尾部标记丁_MANGA_TAIL";
    let malformed = format!("{}{tail}", "乱".repeat(400));
    assert!(parse_translation_json(&malformed, &[bubble(0, "s0")]).is_err(), "这段文本不该被任何回退路径解析成功");

    let jsonl = fs::read_to_string(logs.dir.join("errors.jsonl")).expect("应生成 errors.jsonl");
    let row = jsonl
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|r| r["stage"] == "parse_json_failed")
        .unwrap_or_else(|| panic!("errors.jsonl 中应有 parse_json_failed 记录: {jsonl}"));
    let preview = row["context"]["cleaned_preview"].as_str().expect("cleaned_preview 应是字符串");
    assert_eq!(preview.chars().count(), 200, "预览只保留 200 个字符");
    assert_eq!(preview, malformed.chars().take(200).collect::<String>(), "预览是响应开头的 200 个字符");
    assert_eq!(row["context"]["cleaned_len"], json!(malformed.chars().count()));
    assert!(!jsonl.contains(tail), "第 200 个字符之后的内容不进日志");
}
