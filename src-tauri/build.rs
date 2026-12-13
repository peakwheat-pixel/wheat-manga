fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // WebView 在主线程同步构造 IPC future，给 Windows 主线程保留额外虚拟栈空间。
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    if std::env::var_os("CARGO_FEATURE_CUDA").is_some() {
        for var in ["CUDNN_PATH", "CUDNN_LIB"] {
            if let Ok(base) = std::env::var(var) {
                let p = std::path::PathBuf::from(&base);
                for cand in [p.clone(), p.join("lib"), p.join("lib").join("x64")] {
                    if cand.is_dir() {
                        println!("cargo:rustc-link-search=native={}", cand.display());
                    }
                }
            }
        }
    }
    println!("cargo:rerun-if-env-changed=VC_REDIST_CRT_DIR");
    println!("cargo:rerun-if-changed=../tools/stage_win_crt.mjs");
    if cfg!(target_os = "windows") && !std::path::Path::new("gen/win-crt/msvcp140.dll").exists() {
        let status = std::process::Command::new("node")
            .arg("../tools/stage_win_crt.mjs")
            .status()
            .expect("调用 node ../tools/stage_win_crt.mjs 失败，请确认已安装 Node.js");
        assert!(status.success(), "暂存 Windows MSVC CRT 运行库失败，请检查 VC_REDIST_CRT_DIR 或 VS Build Tools");
    }
    tauri_build::build()
}
