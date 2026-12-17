//! 在子进程中运行会加载 Claude 用户设置的测试，避免读取或执行真实用户配置。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn run_in_isolated_profile(test_name: &str) -> bool {
    if std::env::var_os("RH_HOOK_TEST_ISOLATED").is_some() {
        return false;
    }
    let profile = tempfile::tempdir().unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("USERPROFILE", profile.path())
        .env("RH_HOOK_TEST_ISOLATED", "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    true
}
