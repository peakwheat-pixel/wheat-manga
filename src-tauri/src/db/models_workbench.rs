use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRegionInput {
    pub page_id: String,
    pub bbox_x: f64,
    pub bbox_y: f64,
    pub bbox_w: f64,
    pub bbox_h: f64,
    pub in_bubble: bool,
    pub is_sfx: bool,
    pub writing_mode: String,
    pub source_text: Option<String>,
    pub translated_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateRegionInput {
    pub id: String,
    pub bbox_x: f64,
    pub bbox_y: f64,
    pub bbox_w: f64,
    pub bbox_h: f64,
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
    pub inpaint_mode: String,
    pub translation_locked: bool,
    pub inpaint_locked: bool,
    pub region_locked: bool,
    pub manual_edited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeRegionsInput {
    pub page_id: String,
    pub region_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueMarkerItem {
    pub id: String,
    pub book_id: String,
    pub page_id: String,
    pub region_id: Option<String>,
    pub pos_x: Option<f64>,
    pub pos_y: Option<f64>,
    pub kind: String,
    pub note: String,
    pub state: String,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateIssueMarkerInput {
    pub book_id: String,
    pub page_id: String,
    pub region_id: Option<String>,
    pub pos_x: Option<f64>,
    pub pos_y: Option<f64>,
    pub kind: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateIssueMarkerInput {
    pub id: String,
    pub kind: String,
    pub note: String,
    pub state: String,
}
