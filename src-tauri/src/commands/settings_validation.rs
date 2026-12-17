use crate::db::models::SaveProviderInput;
use crate::db::{repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::security::{credentials, endpoint};

pub(crate) fn validate_setting_key(key: &str) -> AppResult<()> {
    const ALLOWED: [&str; 46] = [
        "inpaint.strategy",
        "inpaint.mask_dilate_offset",
        "detector.conf_threshold",
        "default.sfx_policy",
        "desktop.close_to_tray",
        "desktop.stop_services",
        "desktop.start_hidden",
        "vram.idle_auto_release_secs",
        "vram.auto_unload_llm_on_book_done",
        "vram.kill_llm_on_idle",
        "llm.cache_dir",
        "translation.active_provider_id",
        "translation.active_template_id",
        "translation.timeout_secs",
        "translation.concurrency",
        "model.active.detector",
        "model.active.ocr",
        "model.active.inpaint",
        "model.active.upscale",
        "typeset.default_font_family",
        "typeset.default_font_size",
        "typeset.default_writing_mode",
        "typeset.default_line_height",
        "typeset.default_stroke_width",
        "typeset.default_stroke_color",
        "typeset.default_text_align",
        "typeset.default_block_align",
        "typeset.auto_text_color",
        "typeset.default_text_color",
        "typeset.auto_font_enabled",
        "typeset.narration_font_family",
        "typeset.sfx_font_family",
        "typeset.auto_font_size",
        "typeset.font_size_offset",
        "typeset.box_padding_px",
        "typeset.default_stroke_enabled",
        "typeset.auto_bold",
        "glossary.auto_extract_on_book_run",
        "workbench.default_view_mode",
        "workbench.default_compare_mode",
        "workbench.default_show_text",
        "workbench.default_show_boxes",
        "workbench.default_show_issues",
        "reader.default_direction",
        "reader.mouse_click_turn",
        "reader.mouse_wheel_turn",
    ];
    if !ALLOWED.contains(&key) {
        return Err(AppError::Validation(format!("不允许写入的设置键: {key}")));
    }
    Ok(())
}

pub(crate) fn validate_setting_value(key: &str, value: &serde_json::Value) -> AppResult<()> {
    match key {
        "vram.idle_auto_release_secs" => {
            if !value.as_u64().is_some_and(|secs| secs == 0 || (60..=3600).contains(&secs)) {
                return Err(AppError::Validation(
                    "vram.idle_auto_release_secs 仅允许 0（关闭）或 60..=3600 秒".into(),
                ));
            }
        }
        "vram.auto_unload_llm_on_book_done"
        | "desktop.close_to_tray" | "desktop.stop_services" | "desktop.start_hidden"
        | "vram.kill_llm_on_idle"
        | "typeset.auto_font_enabled"
        | "typeset.auto_font_size"
        | "typeset.auto_text_color"
        | "typeset.default_stroke_enabled"
        | "typeset.auto_bold"
        | "glossary.auto_extract_on_book_run"
        | "workbench.default_show_text"
        | "workbench.default_show_boxes"
        | "workbench.default_show_issues"
        | "reader.mouse_click_turn"
        | "reader.mouse_wheel_turn" => {
            if !value.is_boolean() {
                return Err(AppError::Validation(format!("{key} 仅允许布尔值")));
            }
        }
        "reader.default_direction" => {
            if !value.as_str().is_some_and(|s| matches!(s, "ltr" | "rtl" | "webtoon")) {
                return Err(AppError::Validation("reader.default_direction 仅允许 ltr / rtl / webtoon".into()));
            }
        }
        "workbench.default_view_mode" => {
            if !value.as_str().is_some_and(|s| matches!(s, "clean" | "raw")) {
                return Err(AppError::Validation("workbench.default_view_mode 仅允许 clean 或 raw".into()));
            }
        }
        "workbench.default_compare_mode" => {
            if !value.as_str().is_some_and(|s| matches!(s, "single" | "side_by_side" | "top_bottom")) {
                return Err(AppError::Validation("workbench.default_compare_mode 仅允许 single / side_by_side / top_bottom".into()));
            }
        }
        "typeset.default_writing_mode" => {
            if !value.as_str().is_some_and(|s| matches!(s, "auto" | "vertical" | "horizontal")) {
                return Err(AppError::Validation("typeset.default_writing_mode 仅允许 auto / vertical / horizontal".into()));
            }
        }
        "typeset.default_text_align" | "typeset.default_block_align" => {
            if !value.as_str().is_some_and(|s| matches!(s, "start" | "center" | "end")) {
                return Err(AppError::Validation(format!("{key} 仅允许 start / center / end")));
            }
        }
        "typeset.default_text_color" | "typeset.default_stroke_color" => {
            let Some(s) = value.as_str().map(str::trim) else {
                return Err(AppError::Validation(format!("{key} 仅允许十六进制颜色字符串")));
            };
            let hex = s.strip_prefix('#').unwrap_or("");
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(AppError::Validation(format!("{key} 仅允许 #RRGGBB 格式颜色")));
            }
        }
        "typeset.narration_font_family" | "typeset.sfx_font_family" | "typeset.default_font_family"
        | "translation.active_template_id" => {
            let Some(s) = value.as_str() else {
                return Err(AppError::Validation(format!("{key} 仅允许字符串")));
            };
            if s.chars().count() > 256 {
                return Err(AppError::Validation(format!("{key} 长度不能超过 256 字符")));
            }
        }
        "typeset.default_font_size" => {
            if !value.as_f64().is_some_and(|v| v.is_finite() && (8.0..=180.0).contains(&v)) {
                return Err(AppError::Validation("typeset.default_font_size 仅允许 8..=180 数值".into()));
            }
        }
        "typeset.font_size_offset" => {
            if !value.as_f64().is_some_and(|v| v.is_finite() && (-20.0..=20.0).contains(&v)) {
                return Err(AppError::Validation(
                    "typeset.font_size_offset 仅允许 -20..=20 数值".into(),
                ));
            }
        }
        "typeset.box_padding_px" => {
            if !value.as_f64().is_some_and(|v| v.is_finite() && (-40.0..=80.0).contains(&v)) {
                return Err(AppError::Validation(
                    "typeset.box_padding_px 仅允许 -40..=80 像素数值".into(),
                ));
            }
        }
        "inpaint.mask_dilate_offset" => {
            if !value.as_i64().is_some_and(|v| (-6..=12).contains(&v)) {
                return Err(AppError::Validation(
                    "inpaint.mask_dilate_offset 仅允许 -6..=12 像素整数".into(),
                ));
            }
        }
        "detector.conf_threshold" => {
            if !value.as_f64().is_some_and(|v| v.is_finite() && (0.15..=0.65).contains(&v)) {
                return Err(AppError::Validation(
                    "detector.conf_threshold 仅允许 0.15..=0.65 数值".into(),
                ));
            }
        }
        "inpaint.strategy" => {
            if !value.as_str().is_some_and(|s| matches!(s, "lama" | "auto" | "solid_fill")) {
                return Err(AppError::Validation(
                    "inpaint.strategy 仅允许 lama / auto / solid_fill".into(),
                ));
            }
        }
        "default.sfx_policy" => {
            if !value.as_str().is_some_and(|s| matches!(s, "skip" | "translate")) {
                return Err(AppError::Validation("default.sfx_policy 仅允许 skip / translate".into()));
            }
        }
        // 区间与 pipeline::region_ops::resolve_llm_config 读取时的 clamp(15, 600) 一致
        "translation.timeout_secs" => {
            if !value.as_u64().is_some_and(|v| (15..=600).contains(&v)) {
                return Err(AppError::Validation(
                    "translation.timeout_secs 仅允许 15..=600 秒整数".into(),
                ));
            }
        }
        "translation.concurrency" => {
            if !value.as_u64().is_some_and(|v| (1..=8).contains(&v)) {
                return Err(AppError::Validation(
                    "translation.concurrency 仅允许 1..=8 页整数".into(),
                ));
            }
        }
        // 与 validate_provider_input 的 provider_id 规则一致
        "translation.active_provider_id" => {
            if !value.as_str().is_some_and(|s| {
                !s.is_empty()
                    && s.len() <= 64
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            }) {
                return Err(AppError::Validation(
                    "translation.active_provider_id 仅允许 1-64 位字母、数字、-、_".into(),
                ));
            }
        }
        // 格式与 ai::registry 扫描模型时的 is_valid_plugin_id 一致；空串表示未指定
        "model.active.detector" | "model.active.ocr" | "model.active.inpaint" | "model.active.upscale" => {
            if !value.as_str().is_some_and(|s| s.is_empty() || credentials::is_valid_plugin_id(s)) {
                return Err(AppError::Validation(format!("{key} 仅允许模型标识符或空串")));
            }
        }
        "typeset.default_line_height" => {
            if !value.as_f64().is_some_and(|v| v.is_finite() && (0.8..=3.0).contains(&v)) {
                return Err(AppError::Validation(
                    "typeset.default_line_height 仅允许 0.8..=3.0 数值".into(),
                ));
            }
        }
        "typeset.default_stroke_width" => {
            if !value.as_f64().is_some_and(|v| v.is_finite() && (0.0..=12.0).contains(&v)) {
                return Err(AppError::Validation(
                    "typeset.default_stroke_width 仅允许 0..=12 数值".into(),
                ));
            }
        }
        "llm.cache_dir" => {
            let Some(raw) = value.as_str() else {
                return Err(AppError::Validation("llm.cache_dir 仅允许字符串".into()));
            };
            let s = raw.trim();
            if s.chars().count() > 512 || s.chars().any(|c| c.is_control()) {
                return Err(AppError::Validation("llm.cache_dir 长度或字符无效".into()));
            }
            if !s.is_empty() {
                let p = std::path::Path::new(s);
                if !p.is_absolute() || p.parent().is_none() {
                    return Err(AppError::Validation(
                        "llm.cache_dir 必须是绝对路径且不能为盘符根目录".into(),
                    ));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn save_setting_validated(db: &DbManager, key: String, value: serde_json::Value) -> AppResult<()> {
    validate_setting_key(&key)?;
    validate_setting_value(&key, &value)?;
    repo_settings::set_setting(db, key, value)
}

pub(crate) fn validate_provider_input(input: &SaveProviderInput) -> AppResult<()> {
    let pid = input.provider_id.trim();
    if pid.is_empty()
        || pid.len() > 64
        || !pid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::Validation(
            "provider_id 仅允许 1-64 位字母、数字、-、_".to_string(),
        ));
    }
    endpoint::canonical(&input.base_url)?;
    if input.name.trim().is_empty() || input.model.trim().is_empty() {
        return Err(AppError::Validation("供应商名称与模型名不能为空".to_string()));
    }
    Ok(())
}

pub(crate) fn settings_model_supported(m: &crate::ai::registry::ModelPluginInfo) -> bool {
    if m.sha256_verified == Some(false) { return false; }
    match (m.task.as_str(), m.backend.as_str()) {
        ("detector", "ort") => matches!(m.arch.as_str(), "rfdetr_seg" | "rtdetr_v2"),
        ("ocr", "ort") => m.arch.starts_with("hayai"),
        ("inpaint", "candle") => m.arch.contains("lama"),
        ("upscale", "ort") => true,
        ("inpaint" | "upscale", "http_plugin") => m.defaults.as_ref()
            .and_then(|v| v.get("endpoint")?.as_str()).is_some_and(|s| endpoint::canonical(s).is_ok()),
        _ => false,
    }
}

#[cfg(test)]
#[test]
fn settings_model_compatibility() {
    let mut m: crate::ai::registry::ModelPluginInfo = serde_json::from_value(serde_json::json!({
        "id":"fixture", "name":"Fixture", "task":"detector", "backend":"ort", "arch":"rfdetr_seg",
        "languages":[], "dir_path":"fixture", "weights_ready":true, "total_bytes":1
    })).unwrap();
    assert!(settings_model_supported(&m));
    m.arch = "unsupported".into();
    assert!(!settings_model_supported(&m));
    m.task = "inpaint".into();
    m.backend = "http_plugin".into();
    m.defaults = Some(serde_json::json!({"endpoint":"https://example.invalid/path?query=x"}));
    assert!(!settings_model_supported(&m));
    m.defaults = Some(serde_json::json!({"endpoint":"https://example.invalid/path"}));
    assert!(settings_model_supported(&m));
    m.sha256_verified = Some(false);
    assert!(!settings_model_supported(&m));
}
