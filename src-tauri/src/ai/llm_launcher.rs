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

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::logging;

/// 拉起后等待端口开始监听的时长上限
const SPAWN_WAIT: Duration = Duration::from_secs(20);
/// 等待期间的重试间隔
const SPAWN_POLL: Duration = Duration::from_millis(250);
/// 同一个来源在这么短的时间内不重复拉起，避免多页并发时各拉一次
const SPAWN_DEBOUNCE: Duration = Duration::from_secs(60);

/// 记录最近一次拉起的时间与结果，用于去抖与状态查询
struct SpawnRecord {
    origin: String,
    started: Instant,
    ok: bool,
}

static LAST_SPAWN: Mutex<Vec<SpawnRecord>> = Mutex::new(Vec::new());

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
    tokio::net::TcpStream::connect((host.as_str(), port)).await.is_ok()
}

/// 最近一次拉起是否还在去抖窗口内
fn recent_spawn(origin: &str) -> Option<bool> {
    let guard = LAST_SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .iter()
        .find(|r| r.origin == origin && r.started.elapsed() < SPAWN_DEBOUNCE)
        .map(|r| r.ok)
}

fn record_spawn(origin: &str, ok: bool) {
    let mut guard = LAST_SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|r| r.origin != origin && r.started.elapsed() < SPAWN_DEBOUNCE);
    guard.push(SpawnRecord { origin: origin.to_string(), started: Instant::now(), ok });
}

/// 启动命令只接受本机回环地址。远程地址返回 false，调用方据此拒绝执行
pub fn is_loopback_origin(origin: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(origin) else {
        return false;
    };
    match url.host_str() {
        Some("localhost") | Some("127.0.0.1") | Some("[::1]") | Some("::1") => true,
        Some(host) => host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

/// 按需拉起本机服务：已在监听就什么都不做；否则执行配置的启动命令并等待端口可用。
///
/// `command` 为空表示用户没配置启动命令，直接返回 `NotConfigured`，不产生任何副作用。
pub async fn ensure_running(origin: &str, command: Option<&str>) -> SpawnOutcome {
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
    if is_listening(origin).await {
        return SpawnOutcome::AlreadyRunning;
    }
    // 去抖：并发翻译多页时只拉一次，等它自己起来
    if recent_spawn(origin) == Some(true) {
        return SpawnOutcome::SpawnedAndReady;
    }
    match run_command(cmd) {
        Ok(pid) => {
            // 记下这个 PID：应用退出时只结束自己拉起的实例
            crate::ai::llm_process::record_child(origin, pid);
            logging::log_info(
                "llm_launcher",
                "spawn",
                &format!("已启动本机翻译服务（pid {pid}），等待 {origin} 开始监听"),
            );
            let ready = wait_until_listening(origin).await;
            record_spawn(origin, ready);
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
                json!({ "origin": origin, "command": cmd }),
            );
            record_spawn(origin, false);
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
    [".exe", ".cmd", ".bat", ".com"].iter().any(|ext| lower.ends_with(ext))
}

/// 执行启动命令：解析成参数列表后直接启动，不经 shell。
///
/// 不用 `cmd /C "<整条命令>"` 有两个原因：Windows 的引号规则会让 `cd /d X && app.exe`
/// 这类复合命令解析错位（实测只开了个交互 shell 就退出）；把输入交给 shell 也带来注入面。
fn run_command(command: &str) -> Result<u32, String> {
    let (program, args) = parse_argv(command)?;
    if !is_allowed_program(&program) {
        return Err(format!("启动命令只接受 .exe / .cmd / .bat / .com，收到: {program}"));
    }
    let mut child = Command::new(&program)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动 {program}: {e}"))?;

    let pid = child.id();
    // 命令本身立刻失败时把 stderr 带进错误里，比只报「等待超时」有用得多。
    // 用 try_wait 快速探一次；还在跑就让它继续在后台运行（不 wait，否则会阻塞翻译）
    std::thread::sleep(Duration::from_millis(300));
    match child.try_wait() {
        Ok(Some(status)) => {
            let mut err = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut err);
            }
            let tail = err.trim();
            let detail = if tail.is_empty() { String::new() } else { format!("：{tail}") };
            Err(format!("启动命令立即退出（{status}）{detail}"))
        }
        Ok(None) => {
            // 还在跑：脱离父进程收尾，避免僵尸
            std::mem::drop(child);
            Ok(pid)
        }
        Err(e) => Err(format!("无法查询启动命令状态: {e}")),
    }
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
        matches!(self, Self::AlreadyRunning | Self::SpawnedAndReady | Self::NotConfigured)
    }
}
