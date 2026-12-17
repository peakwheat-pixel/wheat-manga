//! 本机 Basalt 支持按编号约束输出。云端和其他兼容服务仍走原请求协议。
use super::translate::{is_local_loopback_endpoint, LlmEndpointConfig, TranslateBubbleInput};
use serde_json::{json, Value};

pub(super) fn use_schema(cfg: &LlmEndpointConfig) -> bool {
    is_local_loopback_endpoint(&cfg.base_url)
        && cfg
            .provider_id
            .as_deref()
            .is_some_and(|id| id.to_ascii_lowercase().starts_with("basalt"))
}

pub(super) fn response_format(targets: &[TranslateBubbleInput]) -> Value {
    let keys: Vec<_> = targets.iter().map(|b| b.index.to_string()).collect();
    let fields: serde_json::Map<_, _> = keys
        .iter()
        .map(|k| (k.clone(), json!({"type":"string"})))
        .collect();
    json!({"type":"json_schema","json_schema":{
        "name":"numbered_text","strict":true,
        "schema":{"type":"object","properties":fields,"required":keys,"additionalProperties":false}
    }})
}

pub(super) fn retry_body(body: &Value, targets: &[TranslateBubbleInput]) -> Value {
    let mut next = body.clone();
    next["temperature"] = json!(0.1);
    let keys = targets
        .iter()
        .map(|b| format!("\"{}\"", b.index))
        .collect::<Vec<_>>()
        .join(", ");
    let system = next["messages"][0]["content"].as_str().unwrap_or_default();
    next["messages"][0]["content"] = json!(format!(
        "{system}\n重新生成完整 JSON 对象，只允许以下键：{keys}。每个值是字符串，不要输出说明、数组或裸文本。"
    ));
    next
}
