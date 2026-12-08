use rusqlite::Connection;

#[derive(Debug, Clone)]
pub struct TypesetDefaults {
    pub font_family: Option<String>,
    pub auto_font_size: bool,
    pub default_font_size: f64,
    pub default_writing_mode: String,
    pub line_height: f64,
    pub stroke_width: f64,
    pub stroke_color: Option<String>,
    pub text_align: String,
    pub block_align: String,
    pub auto_text_color: bool,
    pub default_text_color: String,
    pub box_padding_px: f64,
}

impl Default for TypesetDefaults {
    fn default() -> Self {
        Self {
            font_family: None,
            auto_font_size: true,
            default_font_size: 26.0,
            default_writing_mode: "auto".to_string(),
            line_height: 1.15,
            stroke_width: 3.0,
            stroke_color: Some("#ffffff".to_string()),
            text_align: "center".to_string(),
            block_align: "center".to_string(),
            auto_text_color: true,
            default_text_color: "#000000".to_string(),
            box_padding_px: 0.0,
        }
    }
}

fn read_setting_json(conn: &Connection, key: &str) -> Option<serde_json::Value> {
    let raw: Option<String> = conn
        .query_row("SELECT value_json FROM app_settings WHERE key = ?1", [key], |r| r.get(0))
        .ok();
    raw.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
}

fn as_non_empty_str(v: Option<serde_json::Value>) -> Option<String> {
    v.and_then(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
}

fn as_finite_f64(v: Option<serde_json::Value>) -> Option<f64> {
    v.and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok())))
        .filter(|n| n.is_finite())
}

fn as_bool_or(v: Option<serde_json::Value>, default: bool) -> bool {
    v.and_then(|x| x.as_bool()).unwrap_or(default)
}

/// 从 `app_settings` 读取全局默认排版样式（合法范围内钳制并回退默认值）
pub fn read_typeset_defaults(conn: &Connection) -> TypesetDefaults {
    let font_family = as_non_empty_str(read_setting_json(conn, "typeset.default_font_family"));
    let auto_font_size = as_bool_or(read_setting_json(conn, "typeset.auto_font_size"), true);
    let default_font_size = as_finite_f64(read_setting_json(conn, "typeset.default_font_size"))
        .map(|v| v.clamp(8.0, 180.0))
        .unwrap_or(26.0);
    let default_writing_mode = as_non_empty_str(read_setting_json(conn, "typeset.default_writing_mode"))
        .filter(|m| matches!(m.as_str(), "auto" | "vertical" | "horizontal"))
        .unwrap_or_else(|| "auto".to_string());
    let line_height = as_finite_f64(read_setting_json(conn, "typeset.default_line_height"))
        .map(|v| v.clamp(0.8, 3.0))
        .unwrap_or(1.15);
    let stroke_enabled = as_bool_or(read_setting_json(conn, "typeset.default_stroke_enabled"), true);
    let stroke_width = if stroke_enabled {
        as_finite_f64(read_setting_json(conn, "typeset.default_stroke_width"))
            .map(|v| v.clamp(0.0, 12.0))
            .unwrap_or(3.0)
    } else {
        0.0
    };
    let configured_stroke_color = as_non_empty_str(read_setting_json(conn, "typeset.default_stroke_color"));
    let stroke_color = if stroke_width <= 0.0 {
        None
    } else if configured_stroke_color.is_some() {
        configured_stroke_color
    } else {
        Some("#ffffff".to_string())
    };
    let text_align = as_non_empty_str(read_setting_json(conn, "typeset.default_text_align"))
        .filter(|a| matches!(a.as_str(), "start" | "center" | "end"))
        .unwrap_or_else(|| "center".to_string());
    let block_align = as_non_empty_str(read_setting_json(conn, "typeset.default_block_align"))
        .filter(|a| matches!(a.as_str(), "start" | "center" | "end"))
        .unwrap_or_else(|| "center".to_string());
    let auto_text_color = as_bool_or(read_setting_json(conn, "typeset.auto_text_color"), true);
    let default_text_color = as_non_empty_str(read_setting_json(conn, "typeset.default_text_color"))
        .unwrap_or_else(|| "#000000".to_string());
    let box_padding_px = as_finite_f64(read_setting_json(conn, "typeset.box_padding_px"))
        .map(|v| v.clamp(-40.0, 80.0))
        .unwrap_or(0.0);

    TypesetDefaults {
        font_family,
        auto_font_size,
        default_font_size,
        default_writing_mode,
        line_height,
        stroke_width,
        stroke_color,
        text_align,
        block_align,
        auto_text_color,
        default_text_color,
        box_padding_px,
    }
}
