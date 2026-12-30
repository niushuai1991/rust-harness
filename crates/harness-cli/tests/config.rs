//! `harness config` 命令集成测试：白名单、读写回环、非法值拒绝与敏感值防回显。
//!
//! 白名单检查在入口处先于任何存储访问，因此拒绝行为与键是否有值无关；
//! 不在测试中预置敏感键数据，避免测试进程与 bin 子进程争用同一数据库。
use std::process::Command;

/// 运行一次 `harness config` 子命令，返回 (stdout, stderr, 是否成功)。
fn run_config(dir: &std::path::Path, args: &[&str]) -> (String, String, bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--data-dir")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.success(),
    )
}

fn set(dir: &std::path::Path, key: &str, value: &str) -> (String, String, bool) {
    run_config(dir, &["config", "set", key, value])
}

const ALL_KEYS: [&str; 14] = [
    "cli.default_model",
    "cli.default_effort",
    "cli.default_preset",
    "app.default_approval_mode",
    "app.token_budget_limit",
    "app.tool_concurrency",
    "app.tool_concurrency_limit",
    "app.tool_timeout_secs",
    "app.auto_memory",
    "app.auto_compaction",
    "app.http_connection_reuse",
    "app.proxy",
    "hooks.compatibility_mode.v1",
    "remote.server_url",
];

#[test]
fn list_is_empty_on_fresh_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let (stdout, _, ok) = run_config(dir.path(), &["config", "list"]);
    assert!(ok);
    assert!(
        stdout.trim().is_empty(),
        "全新数据目录不应列出任何键：{stdout}"
    );
}

#[test]
fn list_all_covers_whitelist_and_shows_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let (stdout, _, ok) = run_config(dir.path(), &["config", "list", "--all"]);
    assert!(ok);
    for key in ALL_KEYS {
        assert!(stdout.contains(key), "list --all 应含 {key}：{stdout}");
    }
    assert!(
        stdout.contains("1000000"),
        "未设置的 token 预算应显示缺省值：{stdout}"
    );
    assert!(
        stdout.contains("120"),
        "未设置的工具时限应显示缺省值：{stdout}"
    );
}

#[test]
fn set_roundtrip_numbers_bools_strings_and_enums() {
    let dir = tempfile::tempdir().unwrap();

    let (_, err, ok) = set(dir.path(), "app.tool_concurrency_limit", "4");
    assert!(ok, "set 数字应成功：{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "app.tool_concurrency_limit"]);
    assert!(ok);
    assert_eq!(stdout.trim(), "4");

    let (_, err, ok) = set(dir.path(), "app.tool_concurrency", "false");
    assert!(ok, "set bool 应成功：{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "app.tool_concurrency"]);
    assert!(ok);
    assert_eq!(stdout.trim(), "false");

    let (_, err, ok) = set(dir.path(), "remote.server_url", "http://127.0.0.1:8787");
    assert!(ok, "set 字符串应成功：{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "remote.server_url"]);
    assert!(ok);
    assert_eq!(stdout.trim(), "http://127.0.0.1:8787");

    let (_, err, ok) = set(dir.path(), "app.default_approval_mode", "guarded");
    assert!(ok, "set 权限模式应成功：{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "app.default_approval_mode"]);
    assert!(ok);
    assert_eq!(stdout.trim(), "guarded", "字符串值应输出裸值");

    let (_, err, ok) = set(dir.path(), "hooks.compatibility_mode.v1", "both");
    assert!(ok, "set Hook 兼容模式应成功：{err}");
    let (stdout, _, ok) = run_config(
        dir.path(),
        &["config", "get", "hooks.compatibility_mode.v1"],
    );
    assert!(ok);
    assert_eq!(stdout.trim(), "both");

    // 已设置键出现在默认 list，未设置键不出现
    let (stdout, _, ok) = run_config(dir.path(), &["config", "list"]);
    assert!(ok);
    for key in [
        "app.tool_concurrency_limit",
        "app.tool_concurrency",
        "remote.server_url",
        "app.default_approval_mode",
        "hooks.compatibility_mode.v1",
    ] {
        assert!(
            stdout.contains(key),
            "已设置键 {key} 应出现在 list：{stdout}"
        );
    }
    assert!(
        !stdout.contains("app.token_budget_limit"),
        "未设置键不应出现在默认 list：{stdout}"
    );
}

#[test]
fn set_rejects_out_of_range_and_invalid_values() {
    let dir = tempfile::tempdir().unwrap();
    for (key, value) in [
        ("app.tool_concurrency_limit", "0"),
        ("app.tool_concurrency_limit", "17"),
        ("app.tool_timeout_secs", "4"),
        ("app.tool_timeout_secs", "3601"),
        ("app.token_budget_limit", "0"),
        ("hooks.compatibility_mode.v1", "bogus"),
        ("app.default_approval_mode", "bogus"),
        ("cli.default_model", "missing-model"),
        ("cli.default_preset", "missing-preset"),
        ("app.tool_concurrency", "not-a-bool"),
        ("app.proxy", "not-an-object"),
    ] {
        let (_, stderr, ok) = set(dir.path(), key, value);
        assert!(!ok, "set {key} {value} 应被拒绝");
        assert!(!stderr.trim().is_empty(), "拒绝时应输出错误：{key} {value}");
    }
    // 全部被拒绝，不得落库
    let (stdout, _, ok) = run_config(dir.path(), &["config", "list"]);
    assert!(ok);
    assert!(
        stdout.trim().is_empty(),
        "全部被拒绝时 list 应为空：{stdout}"
    );
}

#[test]
fn keys_outside_whitelist_are_rejected_for_every_action() {
    let dir = tempfile::tempdir().unwrap();
    // no.such_key 未登记；remote.room_token 是房间配对 token（敏感）；
    // providers/models 是供应商与模型内部存储（凭据引用所在）。
    for key in ["no.such_key", "remote.room_token", "providers", "models"] {
        let (_, stderr, ok) = run_config(dir.path(), &["config", "get", key]);
        assert!(!ok, "get {key} 应被拒绝");
        assert!(stderr.contains("可用键"), "错误应列出可用键：{stderr}");
        let (_, _, ok) = set(dir.path(), key, "x");
        assert!(!ok, "set {key} 应被拒绝");
        let (_, _, ok) = run_config(dir.path(), &["config", "unset", key]);
        assert!(!ok, "unset {key} 应被拒绝");
    }
}

#[test]
fn proxy_url_userinfo_is_masked_on_display() {
    let dir = tempfile::tempdir().unwrap();
    let (_, err, ok) = set(
        dir.path(),
        "app.proxy",
        r#"{"mode":"custom","url":"http://user:secret@127.0.0.1:7890"}"#,
    );
    assert!(ok, "set 代理应成功：{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "app.proxy"]);
    assert!(ok);
    assert!(!stdout.contains("secret"), "显示不得含凭据明文：{stdout}");
    assert!(stdout.contains("***"), "显示应打码 userinfo：{stdout}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "list"]);
    assert!(ok);
    assert!(!stdout.contains("secret"), "list 不得含凭据明文：{stdout}");
    assert!(stdout.contains("***"), "list 应打码 userinfo：{stdout}");
}

#[test]
fn unset_restores_default_and_hides_from_list() {
    let dir = tempfile::tempdir().unwrap();
    let (_, err, ok) = set(dir.path(), "app.tool_concurrency_limit", "2");
    assert!(ok, "{err}");
    let (_, err, ok) = run_config(
        dir.path(),
        &["config", "unset", "app.tool_concurrency_limit"],
    );
    assert!(ok, "unset 应成功：{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "app.tool_concurrency_limit"]);
    assert!(ok);
    assert_eq!(stdout.trim(), "8", "unset 后应回到缺省 8：{stdout}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "list"]);
    assert!(ok);
    assert!(
        !stdout.contains("app.tool_concurrency_limit"),
        "unset 后不应再列出：{stdout}"
    );
}

/// list --describe：行尾追加说明注释，--all 下未设置键标注「未设置」。
#[test]
fn list_describe_appends_comments_and_marks_unset_keys() {
    let dir = tempfile::tempdir().unwrap();
    let (_, err, ok) = set(dir.path(), "app.tool_timeout_secs", "300");
    assert!(ok, "{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "list", "--describe"]);
    assert!(ok, "{err}");
    let line = stdout
        .lines()
        .find(|l| l.starts_with("app.tool_timeout_secs="))
        .expect("已设置键应出现在 describe 输出");
    assert!(line.contains("300"), "{line}");
    assert!(
        line.contains("# 工具执行时限秒数 5–3600（缺省 120）"),
        "已设置键应带说明注释：{line}"
    );
    // 默认模式不含未设置键。
    assert!(!stdout.contains("app.token_budget_limit"));

    let (stdout, _, ok) = run_config(dir.path(), &["config", "list", "--all", "--describe"]);
    assert!(ok, "{err}");
    let line = stdout
        .lines()
        .find(|l| l.starts_with("app.token_budget_limit="))
        .expect("--all 应含未设置键");
    assert!(line.contains("1000000"), "未设置键应显示缺省值：{line}");
    assert!(line.contains("未设置"), "未设置键应标注：{line}");
    let line = stdout
        .lines()
        .find(|l| l.starts_with("cli.default_model="))
        .expect("--all 应含无缺省的未设置键");
    assert!(line.contains("未设置"), "{line}");
}

/// get 未设置的字符串键输出空行（空串即未配置），方便脚本判断。
#[test]
fn get_unset_string_key_prints_empty_line() {
    let dir = tempfile::tempdir().unwrap();
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "cli.default_model"]);
    assert!(ok);
    assert!(stdout.trim().is_empty(), "未设置键应输出空：{stdout:?}");
}

/// set/unset 成功即静默（exit 0、无 stdout），错误走 stderr。
#[test]
fn set_and_unset_are_silent_on_success() {
    let dir = tempfile::tempdir().unwrap();
    let (stdout, stderr, ok) = set(dir.path(), "app.tool_timeout_secs", "300");
    assert!(ok, "{stderr}");
    assert!(stdout.is_empty(), "set 成功不应有输出：{stdout:?}");
    assert!(stderr.is_empty(), "set 成功不应有 stderr：{stderr:?}");
    let (stdout, stderr, ok) =
        run_config(dir.path(), &["config", "unset", "app.tool_timeout_secs"]);
    assert!(ok, "{stderr}");
    assert!(stdout.is_empty(), "unset 成功不应有输出：{stdout:?}");
    assert!(stderr.is_empty(), "unset 成功不应有 stderr：{stderr:?}");
}

/// config 是 settings KV 读写客户端：宿主持有 host.lock 时仍可用；
/// 宿主命令（call 等）保持既有互斥。
#[tokio::test]
async fn config_runs_while_another_host_holds_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    // 模拟桌面端：与 bin 相同的数据目录（同一把 host.lock、同一个 harness.db）。
    let host = harness_runtime::Runtime::open(dir.path().to_path_buf())
        .await
        .unwrap();
    let (_, err, ok) = run_config(dir.path(), &["config", "list"]);
    assert!(ok, "config list 应免锁可用：{err}");
    let (_, err, ok) = set(dir.path(), "app.tool_timeout_secs", "300");
    assert!(ok, "config set 应免锁可用：{err}");
    let (stdout, _, ok) = run_config(dir.path(), &["config", "get", "app.tool_timeout_secs"]);
    assert!(ok);
    assert_eq!(stdout.trim(), "300");

    let output = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--data-dir")
        .arg(dir.path())
        .args(["call", "workspace.list"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "宿主命令应保持 host.lock 互斥");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("HOST_RUNNING"),
        "宿主命令被拒应报 HOST_RUNNING"
    );
    drop(host);
}
