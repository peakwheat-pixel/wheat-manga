use std::io::Cursor;
use std::time::Duration;

use image::{GrayImage, ImageFormat, RgbImage};
use reqwest::Client;

use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{ImageBuffer, InpaintEngine, MaskBuffer, UpscaleEngine};
use crate::error::{AppError, AppResult};
use crate::security::credentials;

struct HttpPluginEndpoint {
    id: String,
    endpoint: String,
    timeout_secs: u64,
    client: Client,
}

impl HttpPluginEndpoint {
    fn from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let endpoint = info
            .defaults
            .as_ref()
            .and_then(|d| d.get("endpoint"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .map(str::to_string)
            .ok_or_else(|| AppError::Validation(format!("http_plugin `{}` 缺少合法 endpoint URL", info.id)))?;
        let timeout_secs = info
            .defaults
            .as_ref()
            .and_then(|d| d.get("timeout_secs"))
            .and_then(|v| v.as_u64())
            .unwrap_or(120)
            .clamp(5, 600);
        let client = Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|e| AppError::Validation(format!("创建 HTTP 插件客户端失败: {e}")))?;
        Ok(Self {
            id: info.id.clone(),
            endpoint,
            timeout_secs,
            client,
        })
    }

    fn post_binary(&self, body: Vec<u8>, extra_headers: &[(&str, &str)]) -> AppResult<Vec<u8>> {
        let token = credentials::get_secret(&credentials::http_plugin_account(&self.id));
        let client = self.client.clone();
        let url = self.endpoint.clone();
        let headers: Vec<(String, String)> = extra_headers
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        let secs = self.timeout_secs;

        let exec = move || async move {
            let mut req = client
                .post(&url)
                .timeout(Duration::from_secs(secs))
                .header("Content-Type", "application/octet-stream");
            if let Some(tok) = token {
                if !tok.trim().is_empty() {
                    req = req.bearer_auth(tok.trim());
                }
            }
            for (k, v) in headers {
                req = req.header(&k, &v);
            }
            let resp = req
                .body(body)
                .send()
                .await
                .map_err(|e| AppError::Validation(format!("请求 HTTP 模型插件失败: {e}")))?;
            if !resp.status().is_success() {
                let code = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                return Err(AppError::Validation(format!(
                    "HTTP 模型插件返回错误 ({code}): {}",
                    txt.chars().take(180).collect::<String>()
                )));
            }
            resp.bytes()
                .await
                .map(|b| b.to_vec())
                .map_err(|e| AppError::Validation(format!("读取 HTTP 模型插件响应失败: {e}")))
        };

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| AppError::Channel(format!("创建 HTTP 插件运行时失败: {e}")))?;
        rt.block_on(exec())
    }
}

fn encode_rgb_png(rgb: &ImageBuffer) -> AppResult<Vec<u8>> {
    let img = RgbImage::from_raw(rgb.width, rgb.height, rgb.rgb.clone())
        .ok_or_else(|| AppError::Validation("构造 RGB 图像缓冲失败".to_string()))?;
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| AppError::Validation(format!("编码 PNG 请求数据失败: {e}")))?;
    Ok(out)
}

fn encode_mask_png(mask: &MaskBuffer) -> AppResult<Vec<u8>> {
    let img = GrayImage::from_raw(mask.width, mask.height, mask.data.clone())
        .ok_or_else(|| AppError::Validation("构造灰度掩膜缓冲失败".to_string()))?;
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| AppError::Validation(format!("编码 PNG 掩膜失败: {e}")))?;
    Ok(out)
}

fn decode_response_rgb(bytes: &[u8]) -> AppResult<ImageBuffer> {
    let dyn_img = image::load_from_memory(bytes)
        .map_err(|e| AppError::Validation(format!("解码 HTTP 插件返回图像失败: {e}")))?;
    let rgb = dyn_img.to_rgb8();
    Ok(ImageBuffer {
        width: rgb.width(),
        height: rgb.height(),
        rgb: rgb.into_raw(),
    })
}

/// 通用 HTTP 擦除/生成式重绘插件（二进制 PNG+Mask 帧协议，凭据走 keyring http_plugin:{model_id}）
pub struct HttpInpaintPlugin(HttpPluginEndpoint);

impl HttpInpaintPlugin {
    pub fn from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        Ok(Self(HttpPluginEndpoint::from_plugin(info)?))
    }
}

impl InpaintEngine for HttpInpaintPlugin {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        let img_png = encode_rgb_png(rgb)?;
        let mask_png = encode_mask_png(mask)?;
        let len_be = (img_png.len() as u32).to_be_bytes();
        let mut frame = Vec::with_capacity(4 + img_png.len() + mask_png.len());
        frame.extend_from_slice(&len_be);
        frame.extend_from_slice(&img_png);
        frame.extend_from_slice(&mask_png);
        let resp_bytes = self.0.post_binary(
            frame,
            &[("X-NM-Task", "inpaint"), ("X-NM-Format", "len32-img-mask-png")],
        )?;
        decode_response_rgb(&resp_bytes)
    }
}

/// 通用 HTTP 超分插件（直接发送 PNG 二进制，返回 PNG/JPEG/WebP）
pub struct HttpUpscalePlugin(HttpPluginEndpoint);

impl HttpUpscalePlugin {
    pub fn from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        Ok(Self(HttpPluginEndpoint::from_plugin(info)?))
    }
}

impl UpscaleEngine for HttpUpscalePlugin {
    fn upscale(&self, rgb: &ImageBuffer, scale: u8) -> AppResult<ImageBuffer> {
        let img_png = encode_rgb_png(rgb)?;
        let scale_str = scale.max(2).to_string();
        let resp_bytes = self.0.post_binary(
            img_png,
            &[("X-NM-Task", "upscale"), ("X-NM-Scale", &scale_str)],
        )?;
        decode_response_rgb(&resp_bytes)
    }
}
