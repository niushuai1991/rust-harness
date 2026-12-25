#[cfg(windows)]
#[tokio::test]
async fn hook_process_receives_stdin_and_returns_exit_status_and_both_streams() {
    use harness_platform::ShellService;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().unwrap();
    let output = ShellService::run_hook_in(
        root.path(),
        "",
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "$s=[Console]::In.ReadToEnd(); [Console]::Out.Write($s); [Console]::Error.Write('denied'); exit 2".into(),
        ],
        b"{\"event\":\"test\"}\n",
        &Default::default(),
        CancellationToken::new(),
        false,
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    assert_eq!(output.stdout, "{\"event\":\"test\"}\n");
    assert_eq!(output.stderr, "denied");
    assert_eq!(output.exit_code, 2);
}

#[cfg(windows)]
#[tokio::test]
async fn hook_rejection_is_preserved_when_process_exits_before_reading_large_input() {
    use harness_platform::ShellService;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;
    let root = tempfile::tempdir().unwrap();
    let output = ShellService::run_hook_in(
        root.path(),
        "",
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "[Console]::Error.Write('denied'); exit 2".into(),
        ],
        &vec![b'x'; 2 * 1024 * 1024],
        &Default::default(),
        CancellationToken::new(),
        false,
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    assert_eq!(output.exit_code, 2);
    assert_eq!(output.stderr, "denied");
}

#[cfg(windows)]
#[tokio::test]
async fn hook_success_does_not_hide_an_incomplete_stdin_write() {
    use harness_platform::ShellService;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;
    let root = tempfile::tempdir().unwrap();
    let result = ShellService::run_hook_in(
        root.path(),
        "",
        "powershell.exe",
        &["-NoProfile".into(), "-Command".into(), "exit 0".into()],
        &vec![b'x'; 2 * 1024 * 1024],
        &Default::default(),
        CancellationToken::new(),
        false,
        Duration::from_secs(30),
    )
    .await;
    assert!(result.is_err(), "未能送达完整输入不能当作成功");
}

#[cfg(windows)]
#[tokio::test]
async fn hook_process_in_scratch_sandbox_receives_input() {
    use harness_platform::{ShellService, WorkspaceManager};
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    let host = tempfile::tempdir().unwrap();
    let manager = WorkspaceManager::new(host.path().to_path_buf()).unwrap();
    let session = uuid::Uuid::new_v4().to_string();
    let root = manager.ensure_scratch_root(&session).unwrap();
    let output = ShellService::run_hook_in(
        &root,
        &session,
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "[Console]::Out.Write([Console]::In.ReadToEnd())".into(),
        ],
        b"sandboxed",
        &Default::default(),
        CancellationToken::new(),
        true,
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    assert_eq!(output.exit_code, 0);
    assert_eq!(output.stdout, "sandboxed");
}

#[cfg(windows)]
#[tokio::test]
async fn hook_process_timeout_terminates_a_running_process() {
    use harness_platform::ShellService;
    use std::time::{Duration, Instant};
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let result = ShellService::run_hook_in(
        root.path(),
        "",
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "Start-Sleep -Seconds 30".into(),
        ],
        b"",
        &Default::default(),
        CancellationToken::new(),
        false,
        Duration::from_millis(250),
    )
    .await
    .unwrap_err();
    assert_eq!(result.code, "HOOK_TIMEOUT");
    assert!(start.elapsed() < Duration::from_secs(8));
}

#[cfg(windows)]
#[tokio::test]
async fn direct_stdio_uses_explicit_working_directory() {
    use harness_platform::ShellService;
    use tokio::io::AsyncReadExt;
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().unwrap();
    let mut child = ShellService::spawn_stdio_in(
        root.path(),
        "",
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "(Get-Location).Path".into(),
        ],
        CancellationToken::new(),
        false,
    )
    .await
    .unwrap();
    let mut output = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        child.read_to_string(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    let observed = std::path::Path::new(output.trim());
    assert_eq!(
        dunce::canonicalize(observed).unwrap(),
        dunce::canonicalize(root.path()).unwrap()
    );
}
#[cfg(windows)]
#[tokio::test]
async fn sandboxed_stdio_uses_scratch_capability_and_root() {
    use harness_platform::{ShellService, WorkspaceManager};
    use tokio::io::AsyncReadExt;
    use tokio_util::sync::CancellationToken;

    let host = tempfile::tempdir().unwrap();
    let manager = WorkspaceManager::new(host.path().to_path_buf()).unwrap();
    let session = uuid::Uuid::new_v4().to_string();
    let root = manager.ensure_scratch_root(&session).unwrap();
    let mut child = ShellService::spawn_stdio_in(
        &root,
        &session,
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "(Get-Location).Path".into(),
        ],
        CancellationToken::new(),
        true,
    )
    .await
    .unwrap();
    let mut output = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        child.read_to_string(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        dunce::canonicalize(output.trim()).unwrap(),
        dunce::canonicalize(&root).unwrap()
    );
}
#[cfg(windows)]
#[tokio::test]
async fn direct_stdio_inherits_common_user_environment() {
    use harness_platform::ShellService;
    use tokio::io::AsyncReadExt;
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().unwrap();
    let names = [
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "USERNAME",
        "SYSTEMDRIVE",
        "SYSTEMROOT",
        "PROCESSOR_ARCHITECTURE",
        "PROGRAMFILES",
    ];
    let probe = format!(
        "'{}'.Split(',') | Where-Object {{ Test-Path Env:$_ }}",
        names.join(",")
    );
    let mut child = ShellService::spawn_stdio_in(
        root.path(),
        "",
        "powershell.exe",
        &["-NoProfile".into(), "-Command".into(), probe],
        CancellationToken::new(),
        false,
    )
    .await
    .unwrap();
    let mut output = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        child.read_to_string(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    let expected: Vec<_> = names
        .into_iter()
        .filter(|name| std::env::var_os(name).is_some())
        .collect();
    assert_eq!(output.lines().map(str::trim).collect::<Vec<_>>(), expected);
}
#[cfg(windows)]
#[tokio::test]
async fn direct_stdio_passes_explicit_environment_values() {
    use harness_platform::ShellService;
    use tokio::io::AsyncReadExt;
    use tokio_util::sync::CancellationToken;
    let root = tempfile::tempdir().unwrap();
    let mut values = std::collections::BTreeMap::new();
    values.insert("MCP_FIXTURE_VALUE".to_owned(), "expected".to_owned());
    values.insert("userprofile".to_owned(), "override".to_owned());
    values.insert("TEMP".to_owned(), "unisolated".to_owned());
    let mut child = ShellService::spawn_stdio_with_env(
        root.path(),
        "",
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "$isolated = ($env:TEMP -ne 'unisolated') -and ($env:TMP -eq $env:TEMP) -and ($env:TMPDIR -eq $env:TEMP); $env:MCP_FIXTURE_VALUE + ':' + $env:USERPROFILE + ':' + $isolated".into(),
        ],
        CancellationToken::new(),
        false,
        &values,
    )
    .await
    .unwrap();
    let mut output = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        child.read_to_string(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(output.trim(), "expected:override:True");
}
#[cfg(windows)]
#[tokio::test]
async fn hook_process_receives_injected_environment_variables() {
    use harness_platform::ShellService;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().unwrap();
    let project_dir = root.path().to_string_lossy().into_owned();
    let mut env = std::collections::BTreeMap::new();
    env.insert("RH_PROJECT_DIR".to_owned(), project_dir.clone());
    env.insert("CLAUDE_PROJECT_DIR".to_owned(), project_dir.clone());
    let output = ShellService::run_hook_in(
        root.path(),
        "",
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "[Console]::Out.Write($env:RH_PROJECT_DIR + ';' + $env:CLAUDE_PROJECT_DIR)".into(),
        ],
        b"",
        &env,
        CancellationToken::new(),
        false,
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    assert_eq!(output.stdout.trim(), format!("{project_dir};{project_dir}"));
}

#[cfg(windows)]
#[tokio::test]
async fn dropping_stdio_terminates_running_process() {
    use harness_platform::ShellService;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio_util::sync::CancellationToken;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let root = tempfile::tempdir().unwrap();
    let child = ShellService::spawn_stdio_in(
        root.path(),
        "",
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "Write-Output $PID; Start-Sleep -Seconds 30".into(),
        ],
        CancellationToken::new(),
        false,
    )
    .await
    .unwrap();
    let mut reader = BufReader::new(child);
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        reader.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    let pid: u32 = line.trim().parse().unwrap();
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    assert!(!handle.is_null());
    drop(reader);
    let result = unsafe { WaitForSingleObject(handle, 5000) };
    unsafe { CloseHandle(handle) };
    assert_eq!(
        result, WAIT_OBJECT_0,
        "server process should exit when its connection is dropped"
    );
}

#[cfg(windows)]
#[test]
fn spaced_path_child_fixture() {
    if std::env::var_os("HARNESS_SPACED_PATH_CHILD").is_some() {
        println!(
            "MCP_ARGUMENTS={}",
            serde_json::to_string(&std::env::args().collect::<Vec<_>>()).unwrap()
        );
    }
}

#[cfg(windows)]
#[tokio::test]
async fn stdio_preserves_executable_and_argument_paths_with_spaces() {
    use harness_platform::ShellService;
    use tokio::io::AsyncReadExt;
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("Program Files").join("Example Server");
    std::fs::create_dir_all(&directory).unwrap();
    let executable = directory.join("test server.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
    let argument = directory
        .join("server script.js")
        .to_string_lossy()
        .into_owned();
    let env = std::collections::BTreeMap::from([(
        "HARNESS_SPACED_PATH_CHILD".to_owned(),
        "1".to_owned(),
    )]);
    let mut child = ShellService::spawn_stdio_with_env(
        root.path(),
        "",
        &executable.to_string_lossy(),
        &[
            "--exact".into(),
            "spaced_path_child_fixture".into(),
            "--nocapture".into(),
            "--skip".into(),
            argument.clone(),
        ],
        CancellationToken::new(),
        false,
        &env,
    )
    .await
    .unwrap();
    let mut output = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        child.read_to_string(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    let json = output
        .lines()
        .find_map(|line| line.split_once("MCP_ARGUMENTS=").map(|(_, value)| value))
        .expect("child must run fixture");
    let args: Vec<String> = serde_json::from_str(json).unwrap();
    // runner 的 tempdir 可能返回 8.3 短名（如 RUNNER~1），spawn 内部会
    // canonicalize 成长名；按解析后的真实路径比较参数保真。
    assert_eq!(
        dunce::canonicalize(&args[0]).unwrap(),
        dunce::canonicalize(&executable).unwrap(),
    );
    assert_eq!(args.last(), Some(&argument));
}

#[cfg(windows)]
#[tokio::test]
async fn hook_spawn_callback_runs_before_process_completion() {
    let root = tempfile::tempdir().unwrap();
    let root_path = root.path().to_path_buf();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        harness_platform::ShellService::run_hook_in_with_spawn_callback(
            &root_path,
            "",
            "powershell.exe",
            &[
                "-NoProfile".into(),
                "-Command".into(),
                "Start-Sleep -Seconds 2".into(),
            ],
            b"{}\n",
            &std::collections::BTreeMap::new(),
            tokio_util::sync::CancellationToken::new(),
            false,
            std::time::Duration::from_secs(30),
            || {
                let _ = sender.send(());
            },
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), receiver)
        .await
        .unwrap()
        .unwrap();
    assert!(!task.is_finished());
    assert_eq!(task.await.unwrap().unwrap().exit_code, 0);
}
