use rusqlite::Connection;

#[derive(Debug, Clone)]
pub struct TypesetDefaults {
    pub font_family: Option<String>,
    pub line_height: f64,
    pub stroke_width: f64,
    pub stroke_color: Option<String>,
    pub text_align: String,
}

impl Default for TypesetDefaults {
    fn default() -> Self {
        Self {
            font_family: None,
            line_height: 1.25,
            stroke_width: 0.0,
            stroke_color: None,
            text_align: "center".to_string(),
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

/// 从 `app_settings` 读取全局默认排版样式（合法范围内钳制并回退默认值）
pub fn read_typeset_defaults(conn: &Connection) -> TypesetDefaults {
    let font_family = as_non_empty_str(read_setting_json(conn, "typeset.default_font_family"));
    let line_height = as_finite_f64(read_setting_json(conn, "typeset.default_line_height"))
        .map(|v| v.clamp(0.8, 3.0))
        .unwrap_or(1.25);
    let stroke_width = as_finite_f64(read_setting_json(conn, "typeset.default_stroke_width"))
        .map(|v| v.clamp(0.0, 12.0))
        .unwrap_or(0.0);
    let configured_stroke_color = as_non_empty_str(read_setting_json(conn, "typeset.default_stroke_color"));
    let stroke_color = if configured_stroke_color.is_some() {
        configured_stroke_color
    } else if stroke_width > 0.0 {
        Some("#ffffff".to_string())
    } else {
        None
    };
    let text_align = as_non_empty_str(read_setting_json(conn, "typeset.default_text_align"))
        .filter(|a| matches!(a.as_str(), "start" | "center" | "end"))
        .unwrap_or_else(|| "center".to_string());

    TypesetDefaults {
        font_family,
        line_height,
        stroke_width,
        stroke_color,
        text_align,
    }
}
