mod artifact_commands;
#[cfg(windows)]
mod browser_backend;
mod commands;
mod desktop;
mod file_plugin_commands;
mod plugin_commands;
mod remote;
pub mod uninstall;
mod web_panel;
use tauri::Manager;

/// 导出前端 TypeScript bindings（仅 `bindings` 特性下编译；常规构建与
/// release 不含 specta-typescript）。手写 types.ts 为前端权威镜像，本
/// 导出仅作对照校验，产物不入 git。
#[cfg(feature = "bindings")]
pub fn export_bindings() -> Result<(), Box<dyn std::error::Error>> {
    let builder = commands::builder();
    builder.export(
        specta_typescript::Typescript::default(),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../frontend/bindings.ts"),
    )?;
    Ok(())
}

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("harness_runtime=info,rust_harness_desktop=info")
        .try_init();
    let commands = commands::builder();
    let mut context = tauri::generate_context!();
    if let Some(arguments) = p1_guest_browser_args() {
        for window in &mut context.config_mut().app.windows {
            window.additional_browser_args = Some(arguments.clone());
        }
    }
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(commands.invoke_handler());
    // Public releases opt in only after configuring a real verification key and endpoint.
    // 配置缺失时跳过注册：updater 插件初始化遇到 null 配置会直接 panic（启动即闪退）。
    #[cfg(feature = "signed-updates")]
    let app = if updater_configured(context.config()) {
        app.plugin(tauri_plugin_updater::Builder::new().build())
    } else {
        app
    };
    app.setup(|app| {
        let root = harness_platform::resolve_data_dir(None)?;
        let runtime = tauri::async_runtime::block_on(harness_runtime::Runtime::open(root))?;
        // 桌面默认权限模式（KV 持久化）→ 运行时默认档：覆盖新会话与定时任务；会话内切档即时生效。
        tauri::async_runtime::block_on(async {
            let stored = runtime
                .store
                .get(commands::DEFAULT_APPROVAL_MODE_KEY)
                .await
                .ok()
                .flatten()
                .and_then(|v| {
                    v.as_str()
                        .and_then(harness_contracts::ApprovalPolicy::parse)
                })
                .unwrap_or(harness_contracts::ApprovalPolicy::Ask);
            runtime.set_default_approval_policy(Some(stored));
        });
        let orchestration = tauri::async_runtime::block_on(async {
            harness_orchestration::install(runtime.clone())
        })?;
        app.manage(orchestration);
        // 桌面端注入可视浏览器后端：browser_* 工具直接驱动「网页」面板的 WebView2；
        // 非 Windows（无 WebView2）保持 headless CDP 后端。
        #[cfg(windows)]
        install_web_panel_browser(app.handle(), &runtime)?;
        #[cfg(not(windows))]
        {
            let browser = tauri::async_runtime::block_on(async {
                harness_browser::install(runtime.clone())
            })?;
            app.manage(browser);
        }
        // 后台运行的会话没有 session_send 的通道。常驻转发持久事件，保证切入会话后
        // 可见插话及随后工具结果；自动化新建会话另发事件更新侧栏。
        // delta/status 走独立流事件：远程发起的回合在桌面也能看到流式增量。
        let automations_handle = app.handle().clone();
        let mut automation_events = runtime.subscribe();
        tauri::async_runtime::spawn(async move {
            loop {
                match automation_events.recv().await {
                    Ok(harness_contracts::LiveEvent::Durable { event }) => {
                        let _ = tauri::Emitter::emit_to(
                            &automations_handle,
                            "main",
                            "session-steering-event",
                            event.clone(),
                        );
                        if event.kind == "automation.triggered" {
                            let _ = tauri::Emitter::emit_to(
                                &automations_handle,
                                "main",
                                "automation-session-created",
                                event.session_id,
                            );
                        }
                    }
                    Ok(
                        event @ (harness_contracts::LiveEvent::Delta { .. }
                        | harness_contracts::LiveEvent::Status { .. }),
                    ) => {
                        let _ = tauri::Emitter::emit_to(
                            &automations_handle,
                            "main",
                            "session-stream-event",
                            event,
                        );
                    }
                    // 常驻监听不因积压退出；丢几条事件只影响该次侧栏刷新。
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
        // 手机远程控制桥接：配置存 KV，状态与命令回环由 remote 模块管理。
        remote::install(app.handle(), runtime.clone())?;
        app.manage(runtime);
        // @ 文件引用候选的文件列表缓存：TTL 内按键查询免重扫（见 harness-platform mentions）。
        app.manage(std::sync::Arc::new(
            harness_platform::MentionFileIndex::new(),
        ));
        desktop::setup(app)?;
        #[cfg(windows)]
        disable_webview2_browser_chrome(app.handle());
        Ok(())
    })
    .run(context)
    .expect("无法启动 Rust Harness");
}

/// 桌面端可视浏览器装配：WebView2 后端（内持面板桥）注册为应用状态并挂给
/// browser_* 工具（install_with）。面板监听与面板命令均经此后端状态取桥，
/// 后端缺失会导致浏览器工具不可用，不会再出现桥静默失效。
#[cfg(windows)]
fn install_web_panel_browser(
    app: &tauri::AppHandle,
    runtime: &std::sync::Arc<harness_runtime::Runtime>,
) -> harness_contracts::AppResult<()> {
    // 面板「忽略证书错误」用户偏好跨重启保留（面板设置菜单持久化，默认关闭）。
    let ignore_certificate_errors = tauri::async_runtime::block_on(async {
        runtime
            .store
            .get(web_panel::IGNORE_CERTIFICATE_ERRORS_KEY)
            .await
            .ok()
            .flatten()
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
    });
    let bridge = browser_backend::new_bridge(app.clone(), ignore_certificate_errors);
    let screenshots_dir = runtime
        .workspaces
        .data_dir()
        .join("browser")
        .join("screenshots");
    let factory = browser_backend::WebView2Factory::new(bridge, screenshots_dir);
    app.manage(factory.backend());
    let browser = tauri::async_runtime::block_on(async {
        harness_browser::install_with(runtime.clone(), factory)
    })?;
    app.manage(browser);
    Ok(())
}

/// 去掉 WebView2 自带的浏览器外壳行为：默认右键菜单（刷新、打印等）和
/// F5/Ctrl+R/Ctrl+P 等浏览器快捷键。tauri 未暴露对应开关，参照 wry
/// `webview2/mod.rs` 中 set_webview_settings 的做法直接调 COM 设置；
/// 不影响 Ctrl+C/V/X 等文本编辑快捷键。
#[cfg(windows)]
fn disable_webview2_browser_chrome(app: &tauri::AppHandle) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
    use windows::core::Interface;

    let Some(window) = app.get_webview_window("main") else {
        tracing::warn!("未找到主窗口，跳过关闭 WebView2 浏览器默认行为");
        return;
    };
    if let Err(error) = window.with_webview(move |webview| {
        let apply = || -> windows::core::Result<()> {
            unsafe {
                let core = webview.controller().CoreWebView2()?;
                let settings = core.Settings()?;
                settings.SetAreDefaultContextMenusEnabled(false)?;
                if let Ok(settings3) = settings.cast::<ICoreWebView2Settings3>() {
                    settings3.SetAreBrowserAcceleratorKeysEnabled(false)?;
                }
            }
            Ok(())
        };
        if let Err(error) = apply() {
            tracing::warn!("关闭 WebView2 默认右键菜单/浏览器快捷键失败：{error}");
        }
    }) {
        tracing::warn!("无法访问 WebView2 平台句柄：{error}");
    }
}

/// updater 插件是否已配置：`plugins.updater` 段存在才注册。插件初始化遇到
/// null 配置会反序列化失败并 panic，所以空配置时必须跳过注册。
#[cfg(any(test, feature = "signed-updates"))]
fn updater_configured(config: &tauri::Config) -> bool {
    config.plugins.0.contains_key("updater")
}

fn p1_guest_browser_args() -> Option<String> {
    p1_guest_browser_args_from(
        std::env::var("P1_SANDBOX_GUEST").ok().as_deref(),
        std::env::var("USERNAME").ok().as_deref(),
        std::env::var("RUST_HARNESS_P1_CDP_PORT").ok().as_deref(),
    )
}

fn p1_guest_browser_args_from(
    marker: Option<&str>,
    username: Option<&str>,
    port: Option<&str>,
) -> Option<String> {
    let port = port?.parse::<u16>().ok().filter(|port| *port >= 1024)?;
    if marker != Some("1") || !username?.eq_ignore_ascii_case("WDAGUtilityAccount") {
        return None;
    }
    Some(format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port}"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn updater_plugin_is_skipped_when_config_missing() {
        assert!(!super::updater_configured(&tauri::Config::default()));
    }

    #[test]
    fn updater_plugin_is_registered_when_config_present() {
        let mut config = tauri::Config::default();
        config
            .plugins
            .0
            .insert("updater".into(), serde_json::json!({"pubkey": "k"}));
        assert!(super::updater_configured(&config));
    }

    #[test]
    fn accepts_debug_port_only_for_the_disposable_p1_guest() {
        assert_eq!(
            super::p1_guest_browser_args_from(Some("1"), Some("WDAGUtilityAccount"), Some("9222")),
            Some("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port=9222".into())
        );
        assert_eq!(
            super::p1_guest_browser_args_from(Some("1"), Some("DesktopUser"), Some("9222")),
            None
        );
        assert_eq!(
            super::p1_guest_browser_args_from(Some("1"), Some("WDAGUtilityAccount"), Some("80")),
            None
        );
    }
}

#[cfg(test)]
mod web_link_tests {
    #[test]
    fn accepts_only_absolute_http_and_https_urls() {
        for url in [
            "https://example.com/a",
            "http://localhost:8080/",
            "about:blank",
        ] {
            assert!(super::web_panel::validated_url(url).is_ok());
        }
        assert!(super::web_panel::external_url("http://127.0.0.1:1420/").is_ok());
        for url in [
            "javascript:alert(1)",
            "file:///C:/secret",
            "//example.com",
            "https://",
            "http://tauri.localhost/",
            "http://127.0.0.1:1420/",
        ] {
            assert!(super::web_panel::validated_url(url).is_err());
        }
    }
}

/// 忽略证书错误用户偏好 KV 读写契约（面板菜单持久化）：布尔值原样往返。
#[test]
fn certificate_error_preference_roundtrips_through_store() {
    let temp = tempfile::tempdir().expect("临时目录");
    let runtime = tauri::async_runtime::block_on(async {
        harness_runtime::Runtime::open(temp.path().join("host"))
            .await
            .expect("Runtime 构建失败")
    });
    tauri::async_runtime::block_on(async {
        runtime
            .store
            .set(
                web_panel::IGNORE_CERTIFICATE_ERRORS_KEY,
                &serde_json::json!(true),
            )
            .await
            .unwrap();
        let stored = runtime
            .store
            .get(web_panel::IGNORE_CERTIFICATE_ERRORS_KEY)
            .await
            .unwrap();
        assert_eq!(stored, Some(serde_json::json!(true)));
    });
}
