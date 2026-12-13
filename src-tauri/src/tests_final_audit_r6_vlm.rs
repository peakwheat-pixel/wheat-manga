use std::sync::mpsc;
use std::time::Duration;

use base64::Engine as _;
use image::{Rgb, RgbImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::translate::{translate_page_bubbles, LlmEndpointConfig, TranslateBubbleInput};
use crate::db::models::PromptTemplateItem;
use crate::tests_final_audit::tmp_fa;

/// 读取一个完整的 HTTP 请求（按 Content-Length 读满请求体），上限 1MB
async fn read_http_request(sock: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 1024 * 1024 {
            break;
        }
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            if buf.len() >= pos + 4 + len {
                break;
            }
        }
    }
    buf
}

/// 向一次性本地端点发起翻译，返回 `(译文, 端点收到的请求体)`
fn translate_and_capture(vlm_enabled: bool, page_image: Option<&RgbImage>) -> (String, String) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    rt.spawn(async move {
        if let Ok((mut sock, _)) = lis.accept().await {
            let _ = tx.send(read_http_request(&mut sock).await);
            let body = r#"{"choices":[{"message":{"content":"{\"0\":\"你好\"}"}}]}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    let cfg = LlmEndpointConfig {
        base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: None, mode: if vlm_enabled { crate::ai::translation_mode::TranslationMode::Vision } else { Default::default() }, provider_id: None, disable_thinking: false, timeout_secs: 15,
    };
    let tpl = PromptTemplateItem {
        id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(),
        is_builtin: true, updated_at: String::new(),
    };
    let parsed = rt.block_on(translate_page_bubbles(
        &reqwest::Client::new(), &cfg, &tpl, &[], &[],
        &[TranslateBubbleInput { id: "r".into(), index: 0, source_text: "こんにちは".into() }],
        page_image,
    ));
    if vlm_enabled && page_image.is_none() {
        assert!(parsed.unwrap_err().to_string().contains("缺少预览图"));
        assert!(rx.try_recv().is_err());
        return (String::new(), String::new());
    }
    let parsed=parsed.unwrap();
    let request = String::from_utf8(rx.recv_timeout(Duration::from_secs(10)).unwrap()).unwrap();
    (parsed.translations["r"].clone(), request.split("\r\n\r\n").nth(1).unwrap().to_string())
}

fn assert_text_only(body: &str, what: &str) {
    let payload: serde_json::Value = serde_json::from_str(body).unwrap();
    for msg in payload["messages"].as_array().unwrap() {
        assert!(msg["content"].is_string(), "{what}：消息内容必须是纯文本字符串");
    }
    assert!(!body.contains("image_url") && !body.contains("data:image"), "{what}：请求体不得含图像数据");
}

/// 看图纠错只在 vlm_enabled 开启且有页面图像时发送预览图，且发送的必须是缩放后的缩略图而非原图
#[test]
fn test_r6_vlm_preview_image_sent_only_when_enabled_and_downscaled() {
    // 1600×400 的页面：长边超过 1024，必须先缩放再发送
    let page = RgbImage::from_pixel(1600, 400, Rgb([250, 250, 250]));
    let (translated, body) = translate_and_capture(true, Some(&page));
    assert_eq!(translated, "你好", "请求应正常往返");
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    let parts = payload["messages"][1]["content"].as_array().expect("开启看图时 user 消息应为多段内容");
    assert_eq!(parts[0]["type"], "text");
    assert_eq!(parts[1]["type"], "image_url");
    let url = parts[1]["image_url"]["url"].as_str().unwrap();
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(url.strip_prefix("data:image/jpeg;base64,").expect("应为 JPEG data URL"))
        .unwrap();
    let size = imagesize::blob_size(&jpeg).unwrap();
    assert_eq!((size.width, size.height), (1024, 256), "长边须缩放到 1024 以内");
    assert!(jpeg.len() < 32 * 1024, "预览图应为压缩缩略图，实际 {} 字节", jpeg.len());

    // 开关关闭：即使有页面图像也只发文本
    let (_, body) = translate_and_capture(false, Some(&page));
    assert_text_only(&body, "开关关闭");
    // 图文模式无预览图时禁止发起请求。
    assert!(translate_and_capture(true, None).1.is_empty());
}

/// 内置预设的看图纠错默认值：本地回环端点开启，云端端点关闭
#[test]
fn test_r6_vlm_builtin_presets_default_by_endpoint_kind() {
    let (_root, _paths, db) = tmp_fa("r6-vlm-preset");
    let settings = crate::db::repo_settings::get_all_settings(&db).unwrap();
    let providers = settings["translation.providers"].as_array().cloned().unwrap_or_default();
    let enabled = |id: &str| {
        providers
            .iter()
            .find(|p| p["provider_id"] == id)
            .unwrap_or_else(|| panic!("缺少内置预设 {id}"))["vlm_enabled"]
            .as_bool()
            .unwrap()
    };
    assert!(enabled("ollama-local"), "本地回环预设应默认开启看图纠错");
    assert!(!enabled("openai-compat"), "云端预设应默认关闭看图纠错");
    assert!(!enabled("sakura-local"), "Sakura 预设保持原有默认值");
}
