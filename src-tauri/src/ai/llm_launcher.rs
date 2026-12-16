//! 本机回环大模型服务的按需拉起、闲置释放与退出清理。
//!
//! 供应商配置里可以带一个可选的启动命令：翻译前若目标地址没有在监听，就执行它把服务拉起来；
//! 闲置超过阈值后沿用 `vram_reclaim` 的既有逻辑卸载模型（只换出模型、不结束进程，下次加载更快）；
//! 应用退出时结束**本程序自己拉起的**进程。手动启动的实例只卸载模型、不结束进程——
//! 同一个端口上是谁拉起的无法可靠区分，只按自己记录的 PID 动手才不会误杀。
//!
//! 安全边界（三层）：
//! 1. 只有本机回环地址（localhost / 127.0.0.1 / ::1）的供应商才允许执行启动命令；
//!    远程地址配了命令一律忽略并记日志，否则「在设置里填个 URL」就等于任意代码执行。
//! 2. **不经 shell**：命令解析成「可执行文件 + 参数列表」后直接 `Command::new`，
//!    不经过 `cmd /C` / `sh -c`，因此 `&&`、`|`、`>` 等 shell 语法不会被解释。
//! 3. 可执行文件后缀限定为 `.exe` / `.cmd` / `.bat` / `.com`，其余一律拒绝。

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use serde_json::json;

use crate::logging;

/// 拉起后等待端口开始监听的时长上限
const SPAWN_WAIT: Duration = Duration::from_secs(90);
/// 等待期间的重试间隔
const SPAWN_POLL: Duration = Duration::from_millis(250);
// 启动期间其他调用等待。拿到锁后再探测，不能凭上次成功就假定服务仍在线。
static START_LOCK: Mutex<()> = Mutex::const_new(());

/// 判断这台机器上是否已有服务在监听该 origin。只做 TCP 连接，不发业务请求
pub async fn is_listening(origin: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(origin) else {
        return false;
    };
    let Some(host) = url.host_str().map(str::to_string) else {
        return false;
    };
    // http 默认 80、https 默认 443；没写 scheme 的按 http 处理
    let port = url.port_or_known_default().unwrap_or(80);
    tokio::time::timeout(
        Duration::from_millis(600),
        tokio::net::TcpStream::connect((host.trim_matches(['[', ']']), port)),
    )
    .await
    .is_ok_and(|result| result.is_ok())
}

/// 启动命令只接受本机回环地址。远程地址返回 false，调用方据此拒绝执行
pub fn is_loopback_origin(origin: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(origin) else {
        return false;
    };
    match url.host_str() {
        Some("localhost") | Some("127.0.0.1") | Some("[::1]") | Some("::1") => true,
        Some(host) => host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

/// 按需拉起本机服务：已在监听就什么都不做；否则执行配置的启动命令并等待端口可用。
///
/// `command` 为空表示用户没配置启动命令，直接返回 `NotConfigured`，不产生任何副作用。
pub async fn ensure_running(
    origin: &str,
    command: Option<&str>,
    cache_dir: Option<&std::path::Path>,
) -> SpawnOutcome {
    let Some(cmd) = command.map(str::trim).filter(|c| !c.is_empty()) else {
        return SpawnOutcome::NotConfigured;
    };
    // 安全检查必须在端口探测之前：远程地址即使端口通着，也绝不能走到执行命令那一步
    if !is_loopback_origin(origin) {
        logging::log_error(
            "llm_launcher",
            "refuse_remote",
            "非本机回环地址不允许执行启动命令，已忽略",
            json!({ "origin": origin }),
        );
        return SpawnOutcome::RefusedRemote;
    }
    let _guard = START_LOCK.lock().await;
    if is_listening(origin).await {
        return SpawnOutcome::AlreadyRunning;
    }
    match run_command(origin, cmd, cache_dir) {
        Ok(pid) => {
            logging::log_info(
                "llm_launcher",
                "spawn",
                &format!("已启动本机翻译服务（pid {pid}），等待 {origin} 开始监听"),
            );
            let ready = wait_until_listening(origin).await;
            if ready {
                SpawnOutcome::SpawnedAndReady
            } else {
                SpawnOutcome::SpawnedButUnreachable
            }
        }
        Err(err) => {
            logging::log_error(
                "llm_launcher",
                "spawn_failed",
                &format!("启动本机翻译服务失败: {err}"),
                json!({ "origin": origin }),
            );
            SpawnOutcome::Failed(err)
        }
    }
}

async fn wait_until_listening(origin: &str) -> bool {
    let deadline = Instant::now() + SPAWN_WAIT;
    while Instant::now() < deadline {
        if is_listening(origin).await {
            return true;
        }
        tokio::time::sleep(SPAWN_POLL).await;
    }
    false
}

/// 把配置的启动命令解析成「可执行文件 + 参数列表」，不做任何 shell 解释。
/// 支持双引号包住带空格的路径，如 `"C:\Program Files\Basalt\basalt.exe" serve`。
/// `&&`、`|`、`>` 会原样作为参数字符串传给程序，不会被当成 shell 语法。
pub(crate) fn parse_argv(command: &str) -> Result<(String, Vec<String>), String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut has_token = false;
    for ch in command.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quote => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if in_quote {
        return Err("启动命令里的双引号没有闭合".to_string());
    }
    if has_token {
        out.push(cur);
    }
    let mut iter = out.into_iter();
    let program = iter.next().ok_or_else(|| "启动命令为空".to_string())?;
    Ok((program, iter.collect()))
}

/// 可执行文件后缀白名单：不让配置项变成「随便执行一个文件」
pub(crate) fn is_allowed_program(program: &str) -> bool {
    let lower = program.to_ascii_lowercase();
    [".exe", ".cmd", ".bat", ".com"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// 执行启动命令：解析成参数列表后直接启动，不经 shell。
///
/// 不用 `cmd /C "<整条命令>"` 有两个原因：Windows 的引号规则会让 `cd /d X && app.exe`
/// 这类复合命令解析错位（实测只开了个交互 shell 就退出）；把输入交给 shell 也带来注入面。
fn run_command(
    origin: &str,
    command: &str,
    cache_dir: Option<&std::path::Path>,
) -> Result<u32, String> {
    let (program, args) = parse_argv(command)?;
    if !is_allowed_program(&program) {
        return Err(format!(
            "启动命令只接受 .exe / .cmd / .bat / .com，收到: {program}"
        ));
    }
    let mut process = Command::new(&program);
    if let Some(dir) = cache_dir {
        super::llm_autostart::prepare_cache_dir(dir)?;
        process
            .env("TEMP", dir)
            .env("TMP", dir)
            .env("WHEAT_LLM_CACHE_DIR", dir);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut process,
        windows_sys::Win32::System::Threading::CREATE_NO_WINDOW
            | windows_sys::Win32::System::Threading::CREATE_SUSPENDED,
    );
    let mut child = process
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动 {program}: {e}"))?;

    #[cfg(windows)]
    let job = {
        let job = super::llm_job::attach(&child);
        if let Err(e) = super::llm_job::resume(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("启动模型服务主线程失败: {e}"));
        }
        job
    };
    let pid = child.id();
    // 用 try_wait 快速探一次；还在跑就让它继续在后台运行（不 wait，否则会阻塞翻译）
    std::thread::sleep(Duration::from_millis(300));
    let status = child.try_wait();
    #[cfg(windows)]
    let descendants = job.as_ref().is_some_and(super::llm_job::has_active_process);
    #[cfg(not(windows))]
    let descendants = false;
    if let Ok(Some(code)) = &status {
        if !descendants {
            return Err(format!(
                "启动命令立即退出（{code}），请检查服务配置与可用内存"
            ));
        }
    }
    // 启动脚本可以先于服务退出。只要作业里还有进程，就继续等待端口并保留清理句柄。
    super::llm_process::track(
        origin,
        child,
        #[cfg(windows)]
        job,
    );
    status
        .map(|_| pid)
        .map_err(|e| format!("无法查询启动命令状态: {e}"))
}

/// `ensure_running` 的结果。调用方只需要知道「能不能继续发请求」
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnOutcome {
    /// 服务已经在监听
    AlreadyRunning,
    /// 用户没有配置启动命令
    NotConfigured,
    /// 已执行命令且端口已就绪
    SpawnedAndReady,
    /// 已执行命令但等到超时端口仍未就绪
    SpawnedButUnreachable,
    /// 远程地址配了启动命令，按安全边界拒绝
    RefusedRemote,
    /// 命令执行失败
    Failed(String),
}

impl SpawnOutcome {
    /// 是否可以继续发翻译请求（由后续请求自己判断成败）
    pub fn can_proceed(&self) -> bool {
        matches!(
            self,
            Self::AlreadyRunning | Self::SpawnedAndReady | Self::NotConfigured
        )
    }
}
