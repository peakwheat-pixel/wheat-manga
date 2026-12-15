use chrono::Utc;
use rusqlite::{params, Connection};

use crate::error::AppResult;

/// 阶段 1 即定型的 SQLite v1 DDL（已兼容 P1-A 章节/标签/容器书/快速工作区升级）
pub const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS books (
  id                 TEXT PRIMARY KEY,
  title              TEXT NOT NULL,
  source_type        TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images', 'collection', 'quick')),
  source_path        TEXT NOT NULL UNIQUE,
  language_hint      TEXT NOT NULL DEFAULT 'auto' CHECK (language_hint IN ('auto', 'ja', 'ko')),
  page_count         INTEGER NOT NULL DEFAULT 0,
  cover_page_id      TEXT,
  sfx_policy         TEXT NOT NULL DEFAULT 'skip' CHECK (sfx_policy IN ('skip', 'translate')),
  description        TEXT NOT NULL DEFAULT '',
  is_quick_workspace INTEGER NOT NULL DEFAULT 0,
  created_at         TEXT NOT NULL,
  updated_at         TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS book_titles (
    book_id TEXT PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    chinese_title TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS chapters (
  id          TEXT PRIMARY KEY,
  book_id     TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  title       TEXT NOT NULL,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  source_type TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images')),
  source_path TEXT NOT NULL,
  page_count  INTEGER NOT NULL DEFAULT 0,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_chapters_book_order ON chapters(book_id, sort_order);

CREATE TABLE IF NOT EXISTS pages (
  id                TEXT PRIMARY KEY,
  book_id           TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  chapter_id        TEXT REFERENCES chapters(id) ON DELETE CASCADE,
  page_index        INTEGER NOT NULL,
  rel_path          TEXT NOT NULL,
  width             INTEGER NOT NULL DEFAULT 0,
  height            INTEGER NOT NULL DEFAULT 0,
  is_webtoon_strip  INTEGER NOT NULL DEFAULT 0,
  status            TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'detected', 'ocr_done', 'translated', 'inpainted', 'done', 'failed')),
  translate_status  TEXT NOT NULL DEFAULT 'pending'
                    CHECK (translate_status IN ('pending', 'done', 'skipped', 'failed')),
  inpaint_status    TEXT NOT NULL DEFAULT 'pending'
                    CHECK (inpaint_status IN ('pending', 'done', 'skipped', 'failed')),
  error_stage       TEXT,
  error_message     TEXT,
  page_locked       INTEGER NOT NULL DEFAULT 0,
  is_trashed        INTEGER NOT NULL DEFAULT 0,
  clean_image_path  TEXT,
  updated_at        TEXT NOT NULL,
  UNIQUE(book_id, page_index)
);
CREATE INDEX IF NOT EXISTS idx_pages_book_status ON pages(book_id, status);
CREATE INDEX IF NOT EXISTS idx_pages_chapter ON pages(chapter_id, page_index);

CREATE TABLE IF NOT EXISTS tags (
  id         TEXT PRIMARY KEY,
  name       TEXT NOT NULL UNIQUE,
  color      TEXT NOT NULL DEFAULT '#64748b',
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS book_tags (
  book_id TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  tag_id  TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY(book_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_book_tags_tag ON book_tags(tag_id);

CREATE TABLE IF NOT EXISTS regions (
  id                  TEXT PRIMARY KEY,
  page_id             TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  sort_order          INTEGER NOT NULL DEFAULT 0,
  panel_index         INTEGER,
  bbox_x              REAL NOT NULL,
  bbox_y              REAL NOT NULL,
  bbox_w              REAL NOT NULL,
  bbox_h              REAL NOT NULL,
  polygon_json        TEXT,
  in_bubble           INTEGER NOT NULL DEFAULT 1,
  is_sfx              INTEGER NOT NULL DEFAULT 0,
  source_text         TEXT NOT NULL DEFAULT '',
  translated_text     TEXT NOT NULL DEFAULT '',
  font_family         TEXT,
  font_size           REAL,
  writing_mode        TEXT NOT NULL DEFAULT 'vertical' CHECK (writing_mode IN ('vertical', 'horizontal')),
  text_color          TEXT NOT NULL DEFAULT '#000000',
  stroke_color        TEXT,
  bg_color            TEXT,
  stroke_width        REAL NOT NULL DEFAULT 0.0,
  rotation            REAL NOT NULL DEFAULT 0.0,
  line_height         REAL NOT NULL DEFAULT 1.25,
  letter_spacing      REAL NOT NULL DEFAULT 0.0,
  text_align          TEXT NOT NULL DEFAULT 'center' CHECK (text_align IN ('start', 'center', 'end')),
  style_json          TEXT NOT NULL DEFAULT '{}',
  inpaint_mode        TEXT NOT NULL DEFAULT 'lama' CHECK (inpaint_mode IN ('lama', 'auto', 'solid_fill', 'custom')),
  translation_locked  INTEGER NOT NULL DEFAULT 0,
  inpaint_locked      INTEGER NOT NULL DEFAULT 0,
  region_locked       INTEGER NOT NULL DEFAULT 0,
  manual_edited       INTEGER NOT NULL DEFAULT 0,
  updated_at          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_regions_page_order ON regions(page_id, sort_order);

CREATE TABLE IF NOT EXISTS glossary_terms (
  id                  TEXT PRIMARY KEY,
  book_id             TEXT REFERENCES books(id) ON DELETE CASCADE,
  source_term         TEXT NOT NULL,
  target_term         TEXT NOT NULL DEFAULT '',
  is_do_not_translate INTEGER NOT NULL DEFAULT 0,
  note                TEXT,
  updated_at          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_glossary_book ON glossary_terms(book_id);

CREATE TABLE IF NOT EXISTS prompt_templates (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL UNIQUE,
  category      TEXT NOT NULL CHECK (category IN ('ja_casual', 'ko_webtoon', 'literal', 'custom')),
  system_prompt TEXT NOT NULL,
  user_prompt   TEXT NOT NULL,
  is_builtin    INTEGER NOT NULL DEFAULT 0,
  updated_at    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS issue_markers (
  id          TEXT PRIMARY KEY,
  book_id     TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  page_id     TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  region_id   TEXT REFERENCES regions(id) ON DELETE SET NULL,
  pos_x       REAL,
  pos_y       REAL,
  kind        TEXT NOT NULL DEFAULT 'translation' CHECK (kind IN ('translation', 'inpaint', 'typeset', 'ocr', 'other')),
  note        TEXT NOT NULL DEFAULT '',
  state       TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'resolved')),
  created_at  TEXT NOT NULL,
  resolved_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_issues_book_state ON issue_markers(book_id, state);

CREATE TABLE IF NOT EXISTS reading_state (
  book_id            TEXT PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
  current_page_index INTEGER NOT NULL DEFAULT 0,
  scroll_offset_y    REAL NOT NULL DEFAULT 0,
  read_direction     TEXT NOT NULL DEFAULT 'rtl' CHECK (read_direction IN ('rtl', 'ltr', 'webtoon')),
  layout_mode        TEXT NOT NULL DEFAULT 'single' CHECK (layout_mode IN ('single', 'double', 'strip')),
  bookmarks_json     TEXT NOT NULL DEFAULT '[]',
  updated_at         TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
"#;

pub(crate) const MATURE_TEMPLATE_ID: &str = "builtin-mature";

/// 初始化建表与幂等内置数据（Prompt 模板和默认非敏感设置）
pub fn init_schema_and_seeds(conn: &Connection) -> AppResult<()> {
    super::schema_migrate::migrate_if_needed(conn)?;
    conn.execute_batch(SCHEMA_SQL)?;
    let now = Utc::now().to_rfc3339();

    let builtins = [
        (
            "builtin-ja-casual",
            "日漫自然口语",
            "ja_casual",
            "你是资深日本漫画汉化翻译，擅长保留角色语气、口癖与对话节奏，输出地道自然的简体中文。",
            "请结合术语表与前后页上下文翻译以下气泡文本，保持人称一致，不添加多余解释。",
        ),
        (
            "builtin-ko-webtoon",
            "韩漫现代条漫",
            "ko_webtoon",
            "你是资深韩国条漫翻译，熟悉现代都市、奇幻与动作题材网漫语境，译文紧凑口语化且适配竖/横排阅读。",
            "请结合术语表翻译以下韩漫对白与旁白，优先使用简洁有力的中文短句。",
        ),
        (
            "builtin-literal",
            "直译校对",
            "literal",
            "你是严谨的漫画校对译者，忠实还原原文语义、敬语层级与专有名词，便于后续精修润色。",
            "请逐句准确直译以下内容，保留原文重点信息并严格遵守禁翻表。",
        ),
        (
            MATURE_TEMPLATE_ID,
            "成人题材（18+）",
            "custom",
            "你是面向成年读者的漫画译者。译成自然的简体中文，准确保留成熟题材的语境、角色关系和语气。不补写原文没有的细节。",
            "逐条翻译允许处理的气泡，遵守术语表。遇到无法处理的个别气泡，能中性概述时使用中性概述，否则标注【待人工校对】。保留对应序号，其他气泡照常翻译。",
        ),
    ];

    for (id, name, category, sys_p, user_p) in builtins {
        conn.execute(
            "INSERT OR IGNORE INTO prompt_templates (id, name, category, system_prompt, user_prompt, is_builtin, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
            params![id, name, category, sys_p, user_p, now],
        )?;
    }

    // 看图纠错默认值：本地回环端点（Ollama）默认开启；云端端点默认关闭，仅用户手动开启时才随请求发送页面缩放预览图
    let default_providers = serde_json::json!([
        {
            "provider_id": "ollama-local",
            "mode": "text",
            "name": "本地 Ollama (Qwen 3.5-9B)",
            "base_url": "http://127.0.0.1:11434/v1",
            "model": "qwen3.5:9b",
            "vlm_enabled": true
        },
        {
            "provider_id": "sakura-local",
            "capability": "text_only",
            "mode": "text",
            "name": "Sakura 日漫专用端点",
            "base_url": "http://127.0.0.1:8080/v1",
            "model": "sakura-14b",
            "vlm_enabled": false
        },
        {
            "provider_id": "openai-compat",
            "mode": "text",
            "name": "云端 OpenAI 兼容 API",
            "base_url": "https://api.openai.com/v1",
            "model": "gpt-4o-mini",
            "vlm_enabled": false
        }
    ]);

    let default_settings = [
        ("inpaint.strategy", serde_json::json!("lama")),
        ("default.sfx_policy", serde_json::json!("skip")),
        ("vram.idle_auto_release_secs", serde_json::json!(300)),
        ("vram.auto_unload_llm_on_book_done", serde_json::json!(false)),
        // 闲置释放时是否连本程序拉起的翻译服务进程一起结束（默认只卸载模型）
        ("vram.kill_llm_on_idle", serde_json::json!(false)),
        ("translation.providers", default_providers),
        ("translation.active_provider_id", serde_json::json!("ollama-local")),
        ("typeset.auto_font_enabled", serde_json::json!(true)),
        ("typeset.narration_font_family", serde_json::json!("")),
        ("typeset.sfx_font_family", serde_json::json!("")),
        ("typeset.auto_font_size", serde_json::json!(true)),
        ("typeset.default_font_size", serde_json::json!(26)),
        ("typeset.default_writing_mode", serde_json::json!("auto")),
        ("typeset.font_size_offset", serde_json::json!(0)),
        ("typeset.box_padding_px", serde_json::json!(0)),
        ("typeset.default_line_height", serde_json::json!(1.15)),
        ("typeset.default_text_align", serde_json::json!("center")),
        ("typeset.default_block_align", serde_json::json!("center")),
        ("typeset.auto_text_color", serde_json::json!(true)),
        ("typeset.default_text_color", serde_json::json!("#000000")),
        ("typeset.default_stroke_enabled", serde_json::json!(true)),
        ("typeset.default_stroke_width", serde_json::json!(3.0)),
        ("typeset.default_stroke_color", serde_json::json!("#ffffff")),
        ("typeset.auto_bold", serde_json::json!(false)),
        ("glossary.auto_extract_on_book_run", serde_json::json!(true)),
        ("workbench.default_view_mode", serde_json::json!("clean")),
        ("workbench.default_compare_mode", serde_json::json!("single")),
        ("workbench.default_show_text", serde_json::json!(true)),
        ("workbench.default_show_boxes", serde_json::json!(true)),
        ("workbench.default_show_issues", serde_json::json!(true)),
    ];

    for (k, v) in default_settings {
        conn.execute(
            "INSERT OR IGNORE INTO app_settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)",
            params![k, v.to_string(), now],
        )?;
    }

    super::schema_migrate::check_foreign_keys(conn)?;
    Ok(())
}
