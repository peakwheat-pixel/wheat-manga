use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TranslationMode {
    #[default]
    Text,
    TextReview,
    Vision,
    VisionReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    #[default]
    Unknown,
    TextOnly,
    Vision,
    Verified,
}

impl TranslationMode {
    pub fn vision(self) -> bool {
        matches!(self, Self::Vision | Self::VisionReview)
    }
    pub fn review(self) -> bool {
        matches!(self, Self::TextReview | Self::VisionReview)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "纯文字翻译",
            Self::TextReview => "纯文字翻译＋校对",
            Self::Vision => "图文翻译",
            Self::VisionReview => "图文翻译＋校对",
        }
    }
    pub fn legacy(review: bool) -> Self {
        if review {
            Self::TextReview
        } else {
            Self::Text
        }
    }
    pub fn validate(self, capability: Capability, allowed: bool) -> AppResult<()> {
        if self.vision() {
            if !matches!(capability, Capability::Vision | Capability::Verified) {
                return Err(AppError::Validation(
                    "模型仅支持文字或尚未验证看图能力，请在设置中测试或改用文字翻译".into(),
                ));
            }
            if !allowed {
                return Err(AppError::Validation(
                    "未授权发送漫画预览图，请在供应商设置中授权或改用文字翻译".into(),
                ));
            }
        }
        Ok(())
    }
}
