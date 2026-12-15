use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegionItem {
    pub id: String,
    pub page_id: String,
    pub sort_order: i64,
    pub panel_index: Option<i64>,
    pub bbox_x: f64,
    pub bbox_y: f64,
    pub bbox_w: f64,
    pub bbox_h: f64,
    pub polygon_json: Option<String>,
    pub in_bubble: bool,
    pub is_sfx: bool,
    pub source_text: String,
    pub translated_text: String,
    pub font_family: Option<String>,
    pub font_size: Option<f64>,
    pub writing_mode: String,
    pub text_color: String,
    pub stroke_color: Option<String>,
    pub bg_color: Option<String>,
    pub stroke_width: f64,
    pub rotation: f64,
    pub line_height: f64,
    pub letter_spacing: f64,
    pub text_align: String,
    pub style_json: String,
    pub inpaint_mode: String,
    pub translation_locked: bool,
    pub inpaint_locked: bool,
    pub region_locked: bool,
    pub manual_edited: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlossaryTermItem {
    pub id: String,
    pub book_id: Option<String>,
    pub source_term: String,
    pub target_term: String,
    pub is_do_not_translate: bool,
    pub note: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveGlossaryInput {
    pub id: Option<String>,
    pub book_id: Option<String>,
    pub source_term: String,
    pub target_term: String,
    pub is_do_not_translate: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavePromptTemplateInput {
    pub id: Option<String>,
    pub name: String,
    pub category: String,
    pub system_prompt: String,
    pub user_prompt: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PipelineProgressEvent {
    pub book_id: String,
    pub page_id: Option<String>,
    pub page_index: usize,
    pub total_pages: usize,
    pub stage: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRunSummary {
    #[serde(default)]
    pub translation: crate::pipeline::translation_stats::Stats,
    pub book_id: String,
    pub total_pages: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub skipped: usize,
    pub canceled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub halt_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VramResidencyStatus {
    pub visual_loaded: bool,
    pub active_visual_slot: Option<String>,
    pub local_llm_origins: Vec<String>,
    pub idle_release_secs: u64,
    pub remaining_secs: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApplyTypesetScopeInput {
    pub book_id: String,
    pub page_id: Option<String>,
    #[serde(default)]
    pub override_manual: bool,
}

/// 一次重排版会改写的范围统计（只读预估，供确认框显示）
#[derive(Debug, Clone, Serialize)]
pub struct TypesetTargetCount {
    pub pages: usize,
    pub regions: usize,
}
