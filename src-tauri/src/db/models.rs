use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagItem {
    pub id: String,
    pub name: String,
    pub color: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterSummary {
    pub id: String,
    pub book_id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    pub sort_order: i64,
    pub source_type: String,
    pub source_path: String,
    pub page_count: i64,
    pub done_count: i64,
    pub failed_count: i64,
    #[serde(default)]
    pub awaiting_translation: i64,
    pub first_page_index: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookSummary {
    pub id: String,
    pub title: String,
    pub chinese_title: String,
    pub source_type: String,
    pub source_path: String,
    pub language_hint: String,
    pub page_count: i64,
    pub cover_page_id: Option<String>,
    pub sfx_policy: String,
    pub description: String,
    pub is_quick_workspace: bool,
    pub chapter_count: i64,
    pub tags: Vec<TagItem>,
    pub done_count: i64,
    pub failed_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageItem {
    pub id: String,
    pub book_id: String,
    pub chapter_id: Option<String>,
    pub page_index: i64,
    pub rel_path: String,
    pub width: i64,
    pub height: i64,
    pub is_webtoon_strip: bool,
    pub status: String,
    pub translate_status: String,
    pub inpaint_status: String,
    pub error_stage: Option<String>,
    pub error_message: Option<String>,
    pub page_locked: bool,
    pub is_trashed: bool,
    pub clean_image_path: Option<String>,
    #[serde(default)]
    pub clean_file_missing: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadingStateItem {
    pub book_id: String,
    pub current_page_index: i64,
    pub scroll_offset_y: f64,
    pub read_direction: String,
    pub layout_mode: String,
    pub bookmarks_json: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptTemplateItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub system_prompt: String,
    pub user_prompt: String,
    pub is_builtin: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub mode: crate::ai::translation_mode::TranslationMode,
    pub capability: crate::ai::translation_mode::Capability,
    pub legacy_images: bool,
    pub local: bool,
    pub provider_id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub vlm_enabled: bool,
    pub disable_thinking: bool,
    pub has_secret: bool,
    /// 本机服务未监听时执行的启动命令；只有回环地址会执行
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveProviderInput {
    pub provider_id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub vlm_enabled: bool,
    #[serde(default)]
    pub disable_thinking: bool,
    pub api_key: Option<String>,
    /// 本机服务未监听时执行的启动命令；留空表示不自动拉起
    #[serde(default)]
    pub launch_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupEntry {
    pub filename: String,
    pub size_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreBackupResult {
    pub db_restored: bool,
    pub cache_restored: bool,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppInfo {
    pub version: String,
    pub data_root: String,
    pub is_portable: bool,
    pub models_dir: String,
    pub fonts_dir: String,
    pub backups_dir: String,
    pub logs_dir: String,
    pub cuda_enabled: bool,
    pub cuda_runtime_ready: bool,
    pub cuda_status_message: String,
    pub vram_budget_note: String,
    /// V65 手动验收开关：数据目录下存在 `nm-v65-throw-workbench.flag` 时为 true，
    /// 前端据此让工作台页面故意抛错，用来肉眼确认页面级错误边界。默认 false
    #[serde(default)]
    pub debug_throw_workbench: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontItem {
    pub name: String,
    /// 列表显示名（族名加子族名，如「Microsoft YaHei Bold」）；外置字体与 name 相同
    pub display_name: String,
    pub filename: String,
    pub path: String,
    pub format: String,
    pub source: String,
}
