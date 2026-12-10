//! `llm_launcher` 的安全边界与命令解析回归。
//!
//! 重点固定两件事：命令被解析成参数列表而不是交给 shell（`&&` 这类语法不生效），
//! 以及只有可执行文件后缀才允许启动。

use super::llm_launcher::*;

#[test]
fn loopback_detection_covers_localhost_and_private_loopbacks() {
    assert!(is_loopback_origin("http://127.0.0.1:8080"));
    assert!(is_loopback_origin("http://localhost:11434"));
    assert!(is_loopback_origin("http://[::1]:8080"));
    // 非回环一律拒绝
    assert!(!is_loopback_origin("http://192.168.1.10:8080"));
    assert!(!is_loopback_origin("https://api.deepseek.com"));
    assert!(!is_loopback_origin(""));
}

#[tokio::test]
async fn unreachable_origin_is_not_listening() {
    // 9 号端口通常没有服务；连不上即视为未监听
    assert!(!is_listening("http://127.0.0.1:9").await);
}

#[test]
fn empty_command_is_not_configured() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let out = rt.block_on(ensure_running("http://127.0.0.1:9", None));
    assert_eq!(out, SpawnOutcome::NotConfigured);
    assert!(out.can_proceed());
}

#[test]
fn remote_origin_refuses_to_run_command() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let out = rt.block_on(ensure_running("https://example.com", Some("echo hi")));
    assert_eq!(out, SpawnOutcome::RefusedRemote);
    assert!(!out.can_proceed());
}

#[test]
fn argv_splits_path_and_arguments_without_shell() {
    let (p, a) = parse_argv(r"C:\ai\basalt\bin\basalt.exe serve --port 8080").unwrap();
    assert_eq!(p, r"C:\ai\basalt\bin\basalt.exe");
    assert_eq!(a, vec!["serve", "--port", "8080"]);
    // 引号包住的路径整体是一个 token
    let (p2, a2) = parse_argv(r#""C:\Program Files\Basalt\basalt.exe" serve"#).unwrap();
    assert_eq!(p2, r"C:\Program Files\Basalt\basalt.exe");
    assert_eq!(a2, vec!["serve"]);
    // 参数里的空格也能用引号保留
    let (_, a3) = parse_argv(r#"app.exe --name "my model""#).unwrap();
    assert_eq!(a3, vec!["--name", "my model"]);
}

#[test]
fn shell_metacharacters_are_plain_arguments_not_executed() {
    // && 不会被当成 shell 的命令连接符，只是普通参数
    let (p, a) = parse_argv(r"C:\ai\app.exe && calc.exe").unwrap();
    assert_eq!(p, r"C:\ai\app.exe");
    assert_eq!(a, vec!["&&", "calc.exe"]);
    // 未闭合的引号直接拒绝，不做猜测
    assert!(parse_argv(r#"app.exe "unterminated"#).is_err());
    assert!(parse_argv("   ").is_err());
}

#[test]
fn only_executable_suffixes_are_accepted() {
    assert!(is_allowed_program(r"C:\ai\basalt\start-basalt.cmd"));
    assert!(is_allowed_program(r"C:\ai\basalt\bin\basalt.exe"));
    assert!(is_allowed_program("app.BAT"));
    // 非可执行文件与裸解释器名一律拒绝（避免把配置项当成任意命令的入口）
    assert!(!is_allowed_program(r"C:\ai\readme.txt"));
    assert!(!is_allowed_program("powershell"));
    assert!(!is_allowed_program("cmd"));
}
