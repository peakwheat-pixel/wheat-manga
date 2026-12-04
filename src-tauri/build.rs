fn main() {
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
    tauri_build::build()
}
