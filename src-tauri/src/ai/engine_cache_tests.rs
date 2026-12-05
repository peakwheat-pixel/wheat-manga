use super::*;
use crate::ai::registry::scan_models_dir;
use sha2::{Digest, Sha256};
use std::fs;

#[test]
fn cache_does_not_cross_backend_or_endpoint() {
    let mut info = ModelPluginInfo {
        id: "shared".into(), name: "model".into(), task: "inpaint".into(),
        backend: "http_plugin".into(), arch: "http".into(), languages: vec![],
        dir_path: ".".into(), weights_ready: true, sha256_verified: None,
        total_bytes: 0, files: vec![], input: None, defaults: None, has_secret: None, error: None,
    };
    let cache = Mutex::new(None);
    let load = |m: &ModelPluginInfo, n| *get_or_load(&cache, m, "", || Ok(Arc::new(n))).unwrap();
    assert_eq!(load(&info, 1), 1);
    assert_eq!(load(&info, 2), 1);
    info.defaults = Some(serde_json::json!({"endpoint":"http://localhost:1"}));
    assert_eq!(load(&info, 3), 3);
    info.backend = "candle".into();
    assert_eq!(load(&info, 4), 4);
}

#[test]
fn partial_hash_is_not_verified_and_duplicate_ids_are_disabled() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    for dir in ["a", "b"] {
        let model = root.join("ocr").join(dir);
        fs::create_dir_all(&model).unwrap();
        fs::write(model.join("weights"), b"x").unwrap();
        fs::write(model.join("tokenizer"), b"y").unwrap();
        let manifest = serde_json::json!({
            "id":"shared", "task":"ocr", "backend":"ort", "arch":"hayai", "name":"model",
            "files":[{"role":"vision","path":"weights","sha256":format!("{:x}",Sha256::digest(b"x"))},
                     {"role":"tokenizer","path":"tokenizer"}]
        });
        fs::write(model.join("model.json"), manifest.to_string()).unwrap();
    }
    let models = scan_models_dir(&root).unwrap();
    assert_eq!(models.len(), 2);
    assert!(models.iter().all(|m| !m.weights_ready && m.sha256_verified.is_none()));
    fs::remove_dir_all(root).unwrap();
}
