//! G16 审核修复回归（NM-090）：扫描模型目录时的凭据探测改为可注入，测试用注入的探测结果，不读写真实的凭据管理器。
//! http 插件发请求时的凭据读取同样走注入点，见本文件最后一个测试。

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::http_plugin::HttpUpscalePlugin;
use crate::ai::registry::{scan_models_dir_with, ModelPluginInfo};
use crate::ai::traits::{ImageBuffer, UpscaleEngine};
use crate::tests_final_audit::{png_bytes, tmp_fa};

const HTTP_ENDPOINT: &str = "https://example.invalid/v1/paint";

/// 一个只有本地权重的检测模型（不是 http_plugin）
fn write_local_model(models: &Path) {
    let dir = models.join("detector").join("local");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("model.json"), serde_json::json!({
        "id": "local", "name": "Local", "task": "detector", "backend": "ort", "arch": "rfdetr_seg", "files": []
    }).to_string()).unwrap();
}

/// 一个 http_plugin 擦除模型：只有它会触发凭据探测
fn write_http_model(models: &Path) {
    let dir = models.join("inpaint").join("remote");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("model.json"), serde_json::json!({
        "id": "remote", "name": "Remote", "task": "inpaint", "backend": "http_plugin",
        "arch": "http", "defaults": { "endpoint": HTTP_ENDPOINT }
    }).to_string()).unwrap();
}

#[test]
fn scan_models_does_not_touch_keyring() {
    let (root, _paths, _db) = tmp_fa("g16-scan-keyring");
    let models = root.join("models");
    write_local_model(&models);

    // 只有本地模型时整次扫描都不该探测凭据：注入一调用就 panic 的探针，测试没有 panic 就是它没被触发的证明
    let boom = |_: &str, _: &str, _: &str| -> bool { panic!("扫描本地模型时不得探测凭据") };
    let scanned = scan_models_dir_with(&models, Some(&boom)).unwrap();
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned[0].has_secret, None);

    // 加入 http_plugin 模型后选择不探测：同样不碰凭据管理器
    write_http_model(&models);
    let scanned = scan_models_dir_with(&models, None).unwrap();
    let remote = scanned.iter().find(|m| m.id == "remote").expect("http_plugin 模型应被扫描到");
    assert!(remote.weights_ready, "{}", remote.error.clone().unwrap_or_default());
    assert_eq!(remote.has_secret, None, "不探测时 has_secret 为空");

    // 需要探测时只经由调用方给的函数：只为 http_plugin 插件调用一次，参数是 (task, model_id, endpoint)，返回值原样进入 has_secret
    let seen: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());
    let scanned = scan_models_dir_with(&models, Some(&|task, id, url| {
        seen.lock().unwrap_or_else(|e| e.into_inner()).push((task.into(), id.into(), url.into()));
        true
    })).unwrap();
    assert_eq!(scanned.iter().find(|m| m.id == "remote").unwrap().has_secret, Some(true));
    assert_eq!(scanned.iter().find(|m| m.id == "local").unwrap().has_secret, None);
    assert_eq!(
        *seen.lock().unwrap_or_else(|e| e.into_inner()),
        [("inpaint".to_string(), "remote".to_string(), HTTP_ENDPOINT.to_string())],
        "只为 http_plugin 插件探测一次凭据"
    );
}

/// 测试注入的凭据记录：生产环境的记录是「地址摘要、看图标志、token」三行，由系统凭据管理器保存
static INJECTED_RECORD: Mutex<Option<String>> = Mutex::new(None);

fn set_record(value: Option<String>) {
    *INJECTED_RECORD.lock().unwrap_or_else(|e| e.into_inner()) = value;
}

fn injected_reader(_: &str) -> crate::error::AppResult<Option<String>> {
    Ok(INJECTED_RECORD.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

/// 记录每个请求的原始内容（请求头在里面），固定返回一张 8×8 的图
fn spawn_plugin_mock(rt: &tokio::runtime::Runtime) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let task = {
        let requests = requests.clone();
        async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                // 请求是请求头加一张 4×4 图的 PNG，远小于缓冲区，读一次就够
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                requests.lock().unwrap_or_else(|e| e.into_inner()).push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let payload = png_bytes(8, 8, [1, 2, 3]);
                let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", payload.len());
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(&payload).await;
            }
        }
    };
    rt.spawn(task);
    (format!("http://{addr}/infer"), requests)
}

/// http 插件发请求时的凭据读取只走注入点：构造插件对象时不读凭据；注入的记录变成 Authorization 头，
/// 没有记录就不带；记录绑定在别的地址上时请求在发出前就被拒绝
#[test]
fn http_plugin_request_reads_credentials_only_through_injection() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (endpoint, requests) = spawn_plugin_mock(&rt);
    let info = ModelPluginInfo {
        id: "up".into(), name: "up".into(), task: "upscale".into(), backend: "http_plugin".into(),
        arch: "http".into(), languages: vec![], dir_path: String::new(),
        weights_ready: true, sha256_verified: None, total_bytes: 0, files: vec![],
        input: None, defaults: Some(serde_json::json!({ "endpoint": endpoint, "scale": 2 })), has_secret: None, error: None,
    };
    let img = ImageBuffer { width: 4, height: 4, rgb: vec![0; 48] };
    let digest = |url: &str| format!("{:x}", Sha256::digest(crate::security::endpoint::canonical(url).unwrap().as_bytes()));
    let plugin = || HttpUpscalePlugin::from_plugin_with(&info, injected_reader).unwrap();

    // 构造插件对象不读凭据：读取函数是「一读就 panic」的替身时照样构造成功
    HttpUpscalePlugin::from_plugin_with(&info, crate::tests::refuse_keyring).unwrap();

    set_record(Some(format!("nm2:{}\n0\nsynthetic-token", digest(&endpoint))));
    assert_eq!(plugin().upscale(&img, 2).unwrap().width, 8, "带上注入的凭据后请求照常成功");

    set_record(None);
    plugin().upscale(&img, 2).unwrap();

    set_record(Some(format!("nm2:{}\n0\nsynthetic-token", digest("https://other.example.org/infer"))));
    assert!(plugin().upscale(&img, 2).is_err(), "绑定在其他地址上的凭据不得用于本地址");

    let requests = requests.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(requests.len(), 2, "被拒绝的那次不发出请求");
    let headers = |req: &String| req.split("\r\n\r\n").next().unwrap_or_default().to_ascii_lowercase();
    assert!(headers(&requests[0]).contains("authorization: bearer synthetic-token"), "注入的凭据应作为 Bearer 头发出");
    assert!(!headers(&requests[1]).contains("authorization:"), "没有凭据记录时不带 Authorization 头");
}
