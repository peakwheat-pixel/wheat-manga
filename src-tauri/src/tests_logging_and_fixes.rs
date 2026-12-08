use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use candle_core::{Device, Tensor};
use serde_json::{json, Value};

use crate::ai::inpaint_fft_gpu::{clear_dft_basis_cache, rfft2_ortho_tensor};
use crate::ai::translate::{parse_translation_json, TranslateBubbleInput};
use crate::logging::{
    append_line_with_limit_for_test, clear_logs, log_error, read_recent_error_logs,
    set_logs_dir_for_test,
};

static LOG_TEST_LOCK: Mutex<()> = Mutex::new(());

fn temp_logs_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nm_v2_log_test_{tag}_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let _ = fs::create_dir_all(&dir);
    dir
}

struct LogDirGuard {
    prev: Option<PathBuf>,
    dir: PathBuf,
}

impl LogDirGuard {
    fn new(tag: &str) -> Self {
        let dir = temp_logs_dir(tag);
        let prev = set_logs_dir_for_test(Some(dir.clone()));
        Self { prev, dir }
    }
}

impl Drop for LogDirGuard {
    fn drop(&mut self) {
        let _ = set_logs_dir_for_test(self.prev.take());
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn mk_bubbles(n: usize) -> Vec<TranslateBubbleInput> {
    (0..n)
        .map(|i| TranslateBubbleInput {
            id: format!("id-{i}"),
            index: i,
            source_text: format!("src-{i}"),
        })
        .collect()
}

#[test]
fn test_logging_redaction_truncation_rotation_and_clear() {
    let _lock = LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let guard = LogDirGuard::new("main");
    let huge = "x".repeat(2500);
    let fake_api_key = format!("sk-{}", uuid::Uuid::new_v4());

    log_error(
        "translate",
        "http_error",
        "请求异常",
        json!({
            "api_key": fake_api_key,
            "authorization": "Bearer abc",
            "token": "tok-xyz",
            "nested": { "secret_token": "hidden" },
            "raw_preview": huge,
            "page_index": 54
        }),
    );

    let jsonl = fs::read_to_string(guard.dir.join("errors.jsonl")).expect("应生成 errors.jsonl");
    let app_log = fs::read_to_string(guard.dir.join("app.log")).expect("应生成 app.log");
    assert!(app_log.contains("[ERROR] [translate/http_error] 请求异常"));

    let row: Value = serde_json::from_str(jsonl.lines().next().unwrap()).unwrap();
    assert!(row.get("ts").and_then(Value::as_str).is_some());
    assert!(row.get("version").and_then(Value::as_str).is_some());
    assert_eq!(row["module"], "translate");
    assert_eq!(row["stage"], "http_error");
    assert_eq!(row["message"], "请求异常");
    assert_eq!(row["context"]["api_key"], "[REDACTED]");
    assert_eq!(row["context"]["authorization"], "[REDACTED]");
    assert_eq!(row["context"]["token"], "[REDACTED]");
    assert_eq!(row["context"]["nested"]["secret_token"], "[REDACTED]");
    assert_eq!(row["context"]["page_index"], 54);
    let preview = row["context"]["raw_preview"].as_str().unwrap();
    assert!(preview.ends_with("...(truncated)"));
    assert!(preview.chars().count() < 2050);

    // 验证小阈值自动轮转与跨文件读取最近 N 条
    let rot_dir = guard.dir.join("rot");
    let _ = fs::create_dir_all(&rot_dir);
    let main_p = rot_dir.join("errors.jsonl");
    let prev_p = rot_dir.join("errors.prev.jsonl");
    for idx in 0..4 {
        append_line_with_limit_for_test(&main_p, &prev_p, &format!("{{\"idx\":{idx}}}"), 25);
    }
    assert!(prev_p.is_file(), "超过字节阈值后应轮转到 errors.prev.jsonl");
    let recent = read_recent_error_logs(&rot_dir, 3).unwrap();
    let lines: Vec<_> = recent.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[2].contains("\"idx\":3"));

    clear_logs(&guard.dir).unwrap();
    assert!(!guard.dir.join("errors.jsonl").exists());
    assert!(!guard.dir.join("app.log").exists());
}

#[test]
fn test_dft_basis_cache_clear_and_recompute_consistency() {
    let dev = Device::Cpu;
    let data: Vec<f32> = (0..(1 * 2 * 8 * 8)).map(|v| (v as f32) * 0.05).collect();
    let x = Tensor::from_vec(data, (1, 2, 8, 8), &dev).unwrap();

    let first = rfft2_ortho_tensor(&x).unwrap().flatten_all().unwrap().to_vec1::<f32>().unwrap();
    clear_dft_basis_cache();
    let second = rfft2_ortho_tensor(&x).unwrap().flatten_all().unwrap().to_vec1::<f32>().unwrap();

    assert_eq!(first, second, "清空 DFT 基缓存并重建后结果应完全一致");
}

#[test]
fn test_translate_parse_fallbacks_and_error_logging() {
    let _lock = LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let guard = LogDirGuard::new("translate_parse");
    let bubbles = mk_bubbles(2);

    // 1. 尾随逗号恢复
    let trailing = r#"{"0": "你好，世界", "1": "再见",}"#;
    let r1 = parse_translation_json(trailing, &bubbles).unwrap();
    assert_eq!(r1["id-0"], "你好，世界");
    assert_eq!(r1["id-1"], "再见");

    // 2. 前缀含 { 说明文字 + 末尾合法 JSON 对象
    let noisy = "说明：格式为 {序号: 译文}，以下是正文：\n{\"0\": \"第一句\", \"1\": \"第二句\"}";
    let r2 = parse_translation_json(noisy, &bubbles).unwrap();
    assert_eq!(r2["id-0"], "第一句");
    assert_eq!(r2["id-1"], "第二句");

    // 3. 等长 JSON 字符串数组回退
    let arr = r#"["数组一", "数组二"]"#;
    let r3 = parse_translation_json(arr, &bubbles).unwrap();
    assert_eq!(r3["id-0"], "数组一");
    assert_eq!(r3["id-1"], "数组二");

    // 4. [0] 译文 行列表回退
    let numbered = "[0] 编号零\n[1] 编号一";
    let r4 = parse_translation_json(numbered, &bubbles).unwrap();
    assert_eq!(r4["id-0"], "编号零");
    assert_eq!(r4["id-1"], "编号一");

    // 5. 彻底畸形文本返回原错误并在 errors.jsonl 记录 raw_preview
    let malformed = "这段输出完全无法作为翻译结果解析 !!!";
    let err = parse_translation_json(malformed, &bubbles).unwrap_err();
    assert!(err.to_string().contains("解析翻译 JSON 失败（响应非合法键值对象）"));
    let logs = read_recent_error_logs(&guard.dir, 10).unwrap();
    assert!(logs.contains("translate_parse"));
    assert!(logs.contains("parse_json_failed"));
    assert!(logs.contains(malformed));

    // 6. 实机第 34 页真实文本回归：译文内部含未转义英文双引号
    let p34 = r#"{"0": ""死人之王"一旦有与自己渊源颇深的人靠近", "1": "力量就会随之增强", "2": "成为不死之身的那家伙虽然肉体不灭", "3": "但灵魂……不，是大脑却在逐年退化", "4": "近年来几乎已是废人状态", "5": "不过这究竟是出于防卫本能", "6": "还是某种执念", "7": "那卡桑先生几次来到大陆的时候……", "8": "啊啊……デッドメイル异常活性化，我一个人根本无法靠近那家伙", "9": "一旦了解自己的人都靠近时", "10": "它的意识就会觉醒，取回全盛时期的实力", "11": "32"}"#;
    let r34 = parse_translation_json(p34, &mk_bubbles(12)).unwrap();
    assert_eq!(r34["id-0"], "\"死人之王\"一旦有与自己渊源颇深的人靠近");
    assert_eq!(r34["id-11"], "32");

    // 7. 混合合法转义 \n / \" 与裸双引号
    let mixed = "{\"0\": \"第一行\n\"引用\"\", \"1\": \"已转义\\\"正常\\\"\"}";
    let r_mixed = parse_translation_json(mixed, &bubbles).unwrap();
    assert_eq!(r_mixed["id-0"], "第一行\n\"引用\"");
    assert_eq!(r_mixed["id-1"], "已转义\"正常\"");
}
