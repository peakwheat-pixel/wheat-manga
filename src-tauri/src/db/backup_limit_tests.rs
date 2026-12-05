//! 备份包限额与白名单（P2-O）的反例固化：恢复与备份自检共用 `check_or_extract`

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::backup_restore::check_or_extract;
use crate::error::AppResult;

type Entry = (String, Vec<u8>);

fn entry(name: &str, data: &[u8]) -> Entry {
    (name.to_string(), data.to_vec())
}

fn build(entries: &[Entry]) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("nmv2-zip-limit-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("backup.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        w.start_file(name.as_str(), opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
    (dir, path)
}

fn check(path: &Path) -> AppResult<String> {
    check_or_extract(fs::File::open(path).unwrap(), None).map(|cache| if cache { "带缓存" } else { "不带缓存" }.to_string())
}

/// 只接受 `library.sqlite`、`manifest.json` 与 `cache/clean/<书>/<页>.png`；其余条目让整个包被拒绝
#[test]
fn backup_zip_whitelist_is_enforced() {
    let base = [entry("library.sqlite", b"sqlite-bytes"), entry("manifest.json", br#"{"schema_version":1,"includes_clean_cache":true}"#)];
    let (dir, path) = build(&[base[0].clone(), base[1].clone(), entry("cache/clean/b/p.png", b"png")]);
    assert_eq!(check(&path).unwrap(), "带缓存");
    let _ = fs::remove_dir_all(dir);

    for (name, what) in [
        ("cache/clean/b/Thumbs.db", "非图片文件"),
        ("cache/clean/b/../../escape.png", "路径穿越"),
        ("cache/clean/b/NUL.png", "保留设备名"),
        ("cache/clean/b/side.png:stream", "备用数据流"),
        ("cache/clean/b/trailing..png ", "以空格结尾"),
    ] {
        let (dir, path) = build(&[base[0].clone(), base[1].clone(), entry(name, b"x")]);
        let err = check(&path).unwrap_err().to_string();
        assert!(err.contains("非法路径"), "{what} {name}: {err}");
        let _ = fs::remove_dir_all(dir);
    }
    // 仅大小写不同的重复条目：在 Windows 上解压会相互覆盖
    let (dir, path) = build(&[
        base[0].clone(), base[1].clone(), entry("cache/clean/b/a.png", b"x"), entry("cache/clean/B/a.png", b"x"),
    ]);
    assert!(check(&path).unwrap_err().to_string().contains("非法路径"), "仅大小写不同的重复条目");
    let _ = fs::remove_dir_all(dir);

    let (dir, path) = build(&[base[1].clone()]);
    assert!(check(&path).unwrap_err().to_string().contains("缺少 library.sqlite"));
    let _ = fs::remove_dir_all(dir);
    // 清单与包内容是否一致由随后的库校验负责，这一层只报告包内是否含缓存
    let (dir, path) = build(&[base[0].clone(), entry("manifest.json", br#"{"schema_version":1,"includes_clean_cache":false}"#), entry("cache/clean/b/p.png", b"png")]);
    assert_eq!(check(&path).unwrap(), "带缓存");
    let _ = fs::remove_dir_all(dir);
}

/// 条目数超过上限的包整体拒绝，不逐个解压
#[test]
fn backup_zip_with_too_many_entries_is_rejected() {
    let mut many: Vec<Entry> = (0..100_001).map(|i| entry(&format!("cache/clean/b/{i}.png"), b"")).collect();
    many.insert(0, entry("library.sqlite", b"sqlite-bytes"));
    let (dir, path) = build(&many);
    assert!(check(&path).unwrap_err().to_string().contains("超过安全上限"));
    let _ = fs::remove_dir_all(dir);
}
