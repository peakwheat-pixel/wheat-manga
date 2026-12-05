use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use sha2::{Digest, Sha256};

static SHA_CACHE: OnceLock<Mutex<HashMap<PathBuf, (u64, u32, u64, String)>>> = OnceLock::new();

pub(super) fn verify_file_sha256(
    path: &Path,
    expected_hex: &str,
    mtime_secs: u64,
    mtime_nanos: u32,
    size: u64,
) -> std::io::Result<bool> {
    let cache = SHA_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((cm, cn, cs, hex)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        if *cm == mtime_secs && *cn == mtime_nanos && *cs == size {
            return Ok(hex.eq_ignore_ascii_case(expected_hex));
        }
    }
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf(), (mtime_secs, mtime_nanos, size, actual.clone()));
    Ok(actual.eq_ignore_ascii_case(expected_hex))
}

