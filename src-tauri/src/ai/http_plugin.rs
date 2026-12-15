use std::io::Cursor;
use std::sync::OnceLock;
use std::time::Duration;

use image::{GrayImage, ImageFormat, RgbImage};
use reqwest::Client;

use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{ImageBuffer, InpaintEngine, MaskBuffer, UpscaleEngine};
use crate::error::{AppError, AppResult};
use crate::security::credentials::{
    http_plugin_account_scoped, safe_http_error_summary, sanitize_remote_error,
};
use crate::security::endpoint::RecordReader;

pub(crate) const MAX_HTTP_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const MAX_HTTP_ERROR_BYTES: usize = 8 * 1024;

static HTTP_PLUGIN_RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn shared_http_runtime() -> AppResult<&'static tokio::runtime::Runtime> {
    if let Some(rt) = HTTP_PLUGIN_RT.get() {
        return Ok(rt);
    }
    let built = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| AppError::Channel(format!("创建 HTTP 插件共享运行时失败: {e}")))?;
    Ok(HTTP_PLUGIN_RT.get_or_init(|| built))
}

pub(crate) async fn read_bounded_bytes(mut resp: reqwest::Response, max_bytes: usize) -> AppResult<Vec<u8>> {
    if let Some(len) = resp.content_length() {
        if len as usize > max_bytes {
            return Err(AppError::Validation(format!(
                "HTTP 响应体积 ({len} bytes) 超出上限 ({max_bytes} bytes)"
            )));
        }
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AppError::Validation(format!("读取 HTTP 响应失败: {}", e.without_url())))?
    {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::Validation(format!(
                "HTTP 响应流超出上限 ({max_bytes} bytes)，已中止读取"
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

struct HttpPluginEndpoint {
    id: String,
    task: String,
    endpoint: String,
    timeout_secs: u64,
    default_scale: u8,
    client: Client,
    /// 凭据记录的读取函数：生产环境读系统凭据管理器，测试注入不触碰它的实现
    read_record: RecordReader,
}

impl HttpPluginEndpoint {
    fn from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        Self::build(info, crate::security::endpoint::default_record_reader())
    }

    /// 测试用：指定凭据记录的读取函数，避免触碰真实的凭据管理器
    #[cfg(test)]
    pub(crate) fn from_plugin_with(info: &ModelPluginInfo, read_record: RecordReader) -> AppResult<Self> {
        Self::build(info, read_record)
    }

    fn build(info: &ModelPluginInfo, read_record: RecordReader) -> AppResult<Self> {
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
        let default_scale = info
            .defaults
            .as_ref()
            .and_then(|d| d.get("scale"))
            .and_then(|v| v.as_u64())
            .map(|v| v.clamp(2, 4) as u8)
            .unwrap_or(2);
        crate::security::endpoint::canonical(&endpoint)?;
        let mut builder = Client::builder();
        if crate::security::endpoint::is_loopback_url(&endpoint) {
            builder = builder.no_proxy();
        }
        let client = builder
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|e| AppError::Validation(format!("创建 HTTP 插件客户端失败: {e}")))?;
        Ok(Self {
            id: info.id.clone(),
            task: info.task.clone(),
            endpoint,
            timeout_secs,
            default_scale,
            client,
            read_record,
        })
    }

    fn post_binary(&self, body: Vec<u8>, extra_headers: &[(&str, &str)]) -> AppResult<Vec<u8>> {
        let token = crate::security::endpoint::plugin_with(
            self.read_record,
            &http_plugin_account_scoped(&self.task, &self.id),
            &self.endpoint,
        )?;
        let client = self.client.clone();
        let url = self.endpoint.clone();
        let headers: Vec<(String, String)> = extra_headers
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        let secs = self.timeout_secs;

        let exec = async move {
            let secrets: Vec<&str> = token.as_deref().into_iter().collect();
            let mut req = client
                .post(&url)
                .timeout(Duration::from_secs(secs))
                .header("Content-Type", "application/octet-stream");
            if let Some(ref tok) = token {
                if !tok.trim().is_empty() {
                    req = req.bearer_auth(tok.trim());
                }
            }
            for (k, v) in headers {
                req = req.header(&k, &v);
            }
            let resp = req.body(body).send().await.map_err(|e| {
                AppError::Validation(format!(
                    "请求 HTTP 模型插件失败: {}",
                    sanitize_remote_error(&e.without_url().to_string(), &secrets)
                ))
            })?;
            if !resp.status().is_success() {
                let code = resp.status();
                let raw_err = read_bounded_bytes(resp, MAX_HTTP_ERROR_BYTES).await.unwrap_or_default();
                let txt = String::from_utf8_lossy(&raw_err);
                return Err(AppError::Validation(safe_http_error_summary(
                    "HTTP 模型插件返回错误",
                    code,
                    &txt,
                    &secrets,
                )));
            }
            read_bounded_bytes(resp, MAX_HTTP_RESPONSE_BYTES).await
        };

        let rt = shared_http_runtime()?;
        if tokio::runtime::Handle::try_current().is_ok() {
            std::thread::scope(|s| {
                s.spawn(|| rt.block_on(exec))
                    .join()
                    .map_err(|_| AppError::Channel("HTTP 插件请求线程异常退出".to_string()))?
            })
        } else {
            rt.block_on(exec)
        }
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

fn decode_response_rgb(bytes: &[u8], expected_dims: Option<(u32, u32)>) -> AppResult<ImageBuffer> {
    let dyn_img = crate::media::image_limits::decode_bounded(bytes)
        .map_err(|e| AppError::Validation(format!("解码 HTTP 插件返回图像失败: {e}")))?;
    let rgb = dyn_img.to_rgb8();
    let (rw, rh) = (rgb.width(), rgb.height());
    if let Some((ew, eh)) = expected_dims {
        if rw != ew || rh != eh {
            return Err(AppError::Validation(format!(
                "HTTP 擦除插件返回图像尺寸 ({rw}x{rh}) 与请求尺寸 ({ew}x{eh}) 不一致"
            )));
        }
    }
    Ok(ImageBuffer {
        width: rw,
        height: rh,
        rgb: rgb.into_raw(),
    })
}

/// 通用 HTTP 擦除/生成式重绘插件（二进制 PNG+Mask 帧协议，凭据走 keyring http_plugin:{task}:{model_id}）
pub struct HttpInpaintPlugin(HttpPluginEndpoint);

impl HttpInpaintPlugin {
    pub fn from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        Ok(Self(HttpPluginEndpoint::from_plugin(info)?))
    }

    /// 测试用：见 `HttpPluginEndpoint::from_plugin_with`
    #[cfg(test)]
    pub(crate) fn from_plugin_with(info: &ModelPluginInfo, read_record: RecordReader) -> AppResult<Self> {
        Ok(Self(HttpPluginEndpoint::from_plugin_with(info, read_record)?))
    }
}

impl InpaintEngine for HttpInpaintPlugin {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        let img_png = encode_rgb_png(rgb)?;
        let mask_png = encode_mask_png(mask)?;
        if img_png.len() > MAX_HTTP_RESPONSE_BYTES || img_png.len().saturating_add(mask_png.len()) > MAX_HTTP_RESPONSE_BYTES {
            return Err(AppError::Validation("HTTP 擦除请求图像编码超出 64MB 帧长度上限".to_string()));
        }
        let img_len_u32 = u32::try_from(img_png.len())
            .map_err(|_| AppError::Validation("HTTP 擦除请求图像长度超出 u32 上限".to_string()))?;
        let mut frame = Vec::with_capacity(4 + img_png.len() + mask_png.len());
        frame.extend_from_slice(&img_len_u32.to_be_bytes());
        frame.extend_from_slice(&img_png);
        frame.extend_from_slice(&mask_png);
        let resp_bytes = self.0.post_binary(
            frame,
            &[("X-NM-Task", "inpaint"), ("X-NM-Format", "len32-img-mask-png")],
        )?;
        decode_response_rgb(&resp_bytes, Some((rgb.width, rgb.height)))
    }
}

/// 通用 HTTP 超分插件（直接发送 PNG 二进制，返回 PNG/JPEG/WebP）
pub struct HttpUpscalePlugin(HttpPluginEndpoint);

impl HttpUpscalePlugin {
    pub fn from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        Ok(Self(HttpPluginEndpoint::from_plugin(info)?))
    }

    /// 测试用：见 `HttpPluginEndpoint::from_plugin_with`
    #[cfg(test)]
    pub(crate) fn from_plugin_with(info: &ModelPluginInfo, read_record: RecordReader) -> AppResult<Self> {
        Ok(Self(HttpPluginEndpoint::from_plugin_with(info, read_record)?))
    }
}

impl UpscaleEngine for HttpUpscalePlugin {
    fn upscale(&self, rgb: &ImageBuffer, scale: u8) -> AppResult<ImageBuffer> {
        if rgb.width == 0 || rgb.height == 0 {
            return Err(AppError::Validation("超分输入图像尺寸无效".to_string()));
        }
        let img_png = encode_rgb_png(rgb)?;
        let eff_scale = if scale >= 2 { scale } else { self.0.default_scale };
        let scale_str = eff_scale.to_string();
        let resp_bytes = self.0.post_binary(
            img_png,
            &[("X-NM-Task", "upscale"), ("X-NM-Scale", &scale_str)],
        )?;
        let out = decode_response_rgb(&resp_bytes, None)?;
        if out.width == 0 || out.height == 0 {
            return Err(AppError::Validation("HTTP 超分插件返回空尺寸图像".to_string()));
        }
        let sx = out.width as f32 / rgb.width as f32;
        let sy = out.height as f32 / rgb.height as f32;
        let req = eff_scale as f32;
        if (sx - req).abs() / req > 0.05 || (sy - req).abs() / req > 0.05 {
            return Err(AppError::Validation(format!(
                "HTTP 超分插件返回倍率 ({sx:.2}x, {sy:.2}x) 与请求倍率 ({eff_scale}x) 不符"
            )));
        }
        Ok(out)
    }
}
