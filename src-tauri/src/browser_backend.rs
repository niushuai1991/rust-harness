//! 「网页」面板 WebView2 的可视浏览器后端：与 headless CDP 后端共用命令契约。
//!
//! 面板 WebView2 既是用户浏览的界面，也是模型 `browser_*` 工具操作的浏览器（人机
//! 共用同一个实例）。执行路径：tokio 任务 → 主线程 `with_webview` → 进程内 CDP
//! （`ICoreWebView2::CallDevToolsProtocolMethod`）→ oneshot 回传；导航等待依赖
//! `NavigationCompleted` 事件转发的 watch 计数。webview 生命周期归 UI 层所有：
//! `close` 与空闲回收只清会话状态（ref 映射），不销毁用户正在查看的页面。

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use base64::Engine;
use harness_browser::backend::{
    BrowserBackend, center, describe_exception, png_size, translate_key,
};
use harness_browser::command::{
    BrowserCommand, CommandOutcome, ElementInfo, ScreenshotInfo, SnapshotView, is_allowed_url,
};
use harness_browser::snapshot::{COLLECT_JS, LOCATE_JS, Located, RawElement};
use harness_contracts::{AppError, AppResult};
use serde_json::{Value, json};
use tauri::Manager;

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(60);
const LOAD_TIMEOUT: Duration = Duration::from_secs(15);
const CLICK_NAVIGATION_WINDOW: Duration = Duration::from_millis(800);
/// 同文档导航的确认窗口：fragment 变化与同文档历史穿梭不触发
/// `NavigationCompleted`，等该事件必然白等满 `LOAD_TIMEOUT`（实测单次 15s）。
const SAME_DOCUMENT_WINDOW: Duration = Duration::from_millis(400);
/// 同文档探针的 CDP 超时：探针只做地址确认，占用 CALL_TIMEOUT 会放大等待。
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// 共享桥：面板 webview 的导航信号、当前 URL 与 ref→locator 会话状态（跨后端实例持久）。
pub struct BrowserBridge {
    app: tauri::AppHandle,
    nav_tx: tokio::sync::watch::Sender<u64>,
    /// ref → CSS locator 映射；仅存在于 Rust 侧，页面脚本不可触碰。
    refs: Mutex<HashMap<String, String>>,
    /// 最近一次导航完成时的页面 URL（`NavigationCompleted` 时刷新）。
    current: Mutex<Option<String>>,
    /// 「忽略证书错误」开关：`ServerCertificateErrorDetected` 事件实时读取，
    /// 用户偏好（面板菜单）跨重启持久，agent 经 browser_configure 的修改仅会话级。
    ignore_certificate_errors: AtomicBool,
    /// 最近一次 `NavigationCompleted` 的结果（导航命令等待后判定成败）。
    last_nav: Mutex<Option<NavOutcome>>,
    /// 浏览器命令执行窗口内的发起会话（工具执行前由管理器注入，命令结束清空）：
    /// 面板创建与 agent 导航的 `web-panel-agent-open` 事件、导航完成回显的
    /// `web-panel-load-status` 事件按它归属到对应会话；窗口外（用户手动导航）
    /// 事件不带会话，由前端归属当前展示会话。
    active_session: Mutex<Option<String>>,
}

/// 最近一次 `NavigationCompleted` 的结果；供导航命令等待后判定成败。
#[derive(Clone, Debug)]
pub(crate) struct NavOutcome {
    pub(crate) success: bool,
    pub(crate) error_status: i32,
}

/// `ensure_webview` 的导航职责：调用方据此决定是否发导航、是否等待完成。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NavDemand {
    /// 面板刚创建，目标导航已在创建流程内发起。
    AlreadyStarted,
    /// 面板已存在，调用方需要自行发起导航。
    Issue,
    /// 面板已在目标页，无需导航与等待。
    OnTarget,
}

pub fn new_bridge(app: tauri::AppHandle, ignore_certificate_errors: bool) -> Arc<BrowserBridge> {
    let (nav_tx, _) = tokio::sync::watch::channel(0);
    Arc::new(BrowserBridge {
        app,
        nav_tx,
        refs: Mutex::new(HashMap::new()),
        current: Mutex::new(None),
        last_nav: Mutex::new(None),
        ignore_certificate_errors: AtomicBool::new(ignore_certificate_errors),
        active_session: Mutex::new(None),
    })
}

impl BrowserBridge {
    fn webview(&self) -> Option<tauri::Webview> {
        self.app.get_webview(crate::web_panel::LABEL)
    }

    /// 记录当前执行浏览器命令的会话（命令串行执行，直接覆盖）。
    pub(crate) fn set_active_session(&self, session_id: Option<String>) {
        *self.active_session.lock().unwrap() = session_id;
    }

    fn nav_current(&self) -> u64 {
        *self.nav_tx.borrow()
    }

    /// 当前「忽略证书错误」开关状态。
    pub(crate) fn ignore_certificate_errors(&self) -> bool {
        self.ignore_certificate_errors.load(Ordering::Relaxed)
    }

    /// 修改「忽略证书错误」开关并向前端广播（面板菜单与 agent 修改共用此路径）。
    pub(crate) fn set_ignore_certificate_errors(&self, enabled: bool) {
        self.ignore_certificate_errors
            .store(enabled, Ordering::Relaxed);
        let _ = tauri::Emitter::emit_to(&self.app, "main", "web-panel-cert-ignore", enabled);
    }

    /// 面板 webview 销毁后复位会话状态：ref 映射、当前 URL 与最近导航结果一并失效。
    pub(crate) fn reset_session_state(&self) {
        let mut refs = self.refs.lock().unwrap();
        let mut current = self.current.lock().unwrap();
        let mut last_nav = self.last_nav.lock().unwrap();
        reset_panel_state(&mut refs, &mut current, &mut last_nav);
    }

    /// 等待下一次导航完成（`NavigationCompleted`）；超时返回 false，不视为失败。
    async fn wait_navigation(&self, before: u64, timeout: Duration) -> bool {
        let mut rx = self.nav_tx.subscribe();
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if *rx.borrow_and_update() > before {
                return true;
            }
            match tokio::time::timeout_at(deadline, rx.changed()).await {
                Ok(Ok(())) => continue,
                _ => return false,
            }
        }
    }

    /// 等待导航落地并判定成败，返回导航是否已确认完成（事件或同文档探针）。
    ///
    /// 同文档导航（fragment 变化、同文档历史穿梭）不触发 `NavigationCompleted`：
    /// 目标已知且与当前页仅 fragment 不同、或目标未知（后退/前进/刷新）时先等
    /// `SAME_DOCUMENT_WINDOW`，未到即用地址探针确认，探针不成立才继续等满
    /// `LOAD_TIMEOUT`。跨文档导航保持原语义：等满超时，超时不视为失败。
    async fn settle_navigation(
        &self,
        before: u64,
        previous: Option<&str>,
        target: Option<&str>,
    ) -> AppResult<bool> {
        let same_document = target.is_some_and(|target| fragment_only_change(previous, target));
        if !same_document && target.is_some() {
            if self.wait_navigation(before, LOAD_TIMEOUT).await {
                self.finish_navigation()?;
                return Ok(true);
            }
            self.refs.lock().unwrap().clear();
            return Ok(false);
        }
        if self.wait_navigation(before, SAME_DOCUMENT_WINDOW).await {
            self.finish_navigation()?;
            return Ok(true);
        }
        if self.probe_navigation(previous, target).await {
            return Ok(true);
        }
        if !self
            .wait_navigation(before, LOAD_TIMEOUT - SAME_DOCUMENT_WINDOW)
            .await
        {
            self.refs.lock().unwrap().clear();
            return Ok(false);
        }
        self.finish_navigation()?;
        Ok(true)
    }

    /// 事件已到：清 ref 映射，并按 `IsSuccess`/`WebErrorStatus` 判定导航成败。
    fn finish_navigation(&self) -> AppResult<()> {
        self.refs.lock().unwrap().clear();
        if let Some(outcome) = self.last_nav.lock().unwrap().take()
            && !outcome.success
        {
            return Err(AppError::new(
                "NAVIGATION_FAILED",
                format!(
                    "导航失败：{}",
                    describe_web_error_status(outcome.error_status)
                ),
            ));
        }
        Ok(())
    }

    /// 同文档导航探针：短窗口内没等到事件时，用 CDP 读一次页面地址确认是否
    /// 已按预期切换（命中则刷新当前 URL 并清 ref 映射）。
    async fn probe_navigation(&self, previous: Option<&str>, target: Option<&str>) -> bool {
        let Ok(value) = self
            .cdp(
                "Runtime.evaluate",
                json!({"expression": "location.href", "returnByValue": true}),
                PROBE_TIMEOUT,
            )
            .await
        else {
            return false;
        };
        let Some(probed) = value["result"]["value"].as_str() else {
            return false;
        };
        if !probe_confirms_navigation(previous, target, probed) {
            return false;
        }
        *self.current.lock().unwrap() = Some(probed.to_string());
        self.refs.lock().unwrap().clear();
        true
    }

    /// 在主线程对面板 webview 的 CoreWebView2 执行一次 COM 调用并等待结果。
    pub(crate) async fn with_core<T, F>(&self, f: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(
                &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
            ) -> windows::core::Result<T>
            + Send
            + 'static,
    {
        let view = self
            .webview()
            .ok_or_else(|| AppError::new("WEBVIEW_UNAVAILABLE", "网页面板尚未创建"))?;
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<T, String>>();
        let slot = Arc::new(Mutex::new(Some(tx)));
        let handler_slot = slot.clone();
        let dispatched = view.with_webview(move |platform| {
            let exec = || -> windows::core::Result<T> {
                let core = unsafe { platform.controller().CoreWebView2()? };
                f(&core)
            };
            if let Some(tx) = handler_slot.lock().unwrap().take() {
                // 接收端已丢弃（调用超时/取消）时结果自然作废。
                let _ = tx.send(exec().map_err(|e| e.to_string()));
            }
        });
        if dispatched.is_err()
            && let Some(tx) = slot.lock().unwrap().take()
        {
            let _ = tx.send(Err("无法访问面板 webview".into()));
        }
        let result = tokio::time::timeout(CALL_TIMEOUT, rx)
            .await
            .map_err(|_| AppError::new("WEBVIEW_TIMEOUT", "CoreWebView2 调用超时"))?
            .map_err(|_| AppError::new("WEBVIEW_CDP", "调用通道已关闭"))?
            .map_err(|e| AppError::new("WEBVIEW_CDP", e))?;
        Ok(result)
    }

    /// 确保面板 webview 存在，返回面板与导航职责；不存在时以 `initial` 创建
    /// （创建流程内已导航到目标）并通知前端弹出抽屉。
    async fn ensure_webview(
        &self,
        initial: Option<&str>,
    ) -> AppResult<(tauri::Webview, NavDemand)> {
        if let Some(view) = self.webview() {
            let on_target = initial.is_some() && self.current.lock().unwrap().as_deref() == initial;
            if !on_target && let Some(url) = initial {
                // 面板已存在时的 agent 导航同样联动前端：面板是全局单实例，此时
                // 发起会话可能不是当前展示会话。事件带发起会话，前端按会话归属
                // 网页 tab（归属当前会话弹出，其他会话只记录不弹）。预置当前 URL
                // 防止 agent-open 弹出回环 web_panel_open 对同一目标重复导航。
                *self.current.lock().unwrap() = Some(url.to_string());
                let payload =
                    agent_open_payload(url, self.active_session.lock().unwrap().as_deref());
                let _ = tauri::Emitter::emit_to(&self.app, "main", "web-panel-agent-open", payload);
            }
            return Ok((
                view,
                if on_target {
                    NavDemand::OnTarget
                } else {
                    NavDemand::Issue
                },
            ));
        }
        let url = initial.unwrap_or("about:blank").to_string();
        let view = crate::web_panel::create_panel_webview(&self.app, &url)
            .await
            .map_err(|e| AppError::new("WEBVIEW_UNAVAILABLE", e))?;
        // 预置当前 URL：后端随后的导航完成前，前端经 agent-open 弹出面板时
        // 不会再对同一 URL 发起第二次导航。
        *self.current.lock().unwrap() = Some(url.clone());
        // 事件带上发起会话：前端按会话归属网页 tab，非当前会话只记录不弹出。
        let payload = agent_open_payload(&url, self.active_session.lock().unwrap().as_deref());
        let _ = tauri::Emitter::emit_to(&self.app, "main", "web-panel-agent-open", payload);
        Ok((view, NavDemand::AlreadyStarted))
    }

    /// 在面板 webview 上发起一次进程内 CDP 调用并等待完成。
    async fn cdp(&self, method: &str, params: Value, timeout: Duration) -> AppResult<Value> {
        let view = self
            .webview()
            .ok_or_else(|| AppError::new("WEBVIEW_UNAVAILABLE", "网页面板尚未创建"))?;
        self.cdp_on(&view, method, params, timeout).await
    }

    async fn cdp_on(
        &self,
        view: &tauri::Webview,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> AppResult<Value> {
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
        // oneshot 发送端只有一个会真正持有：完成回调先到则用回调，COM 调用同步失败则用兜底。
        let slot = Arc::new(Mutex::new(Some(tx)));
        let method = method.to_string();
        let params = params.to_string();
        let handler_slot = slot.clone();
        view.with_webview(move |platform| {
            let run = || -> windows::core::Result<()> {
                let controller = platform.controller();
                let core = unsafe { controller.CoreWebView2()? };
                let handler = webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(
                    Box::new(move |result, result_json| {
                        if let Some(tx) = handler_slot.lock().unwrap().take() {
                            let _ = match result {
                                Ok(()) => tx.send(Ok(result_json.to_string())),
                                Err(error) => tx.send(Err(format!("CDP 调用失败：{error}"))),
                            };
                        }
                        Ok(())
                    }),
                );
                unsafe {
                    // 签名顺序：methodname、parametersasjson、handler（回调在最后）。
                    core.CallDevToolsProtocolMethod(
                        &windows::core::HSTRING::from(&method),
                        &windows::core::HSTRING::from(&params),
                        &handler,
                    )?;
                }
                Ok(())
            };
            if let Err(error) = run()
                && let Some(tx) = slot.lock().unwrap().take()
            {
                let _ = tx.send(Err(error.to_string()));
            }
        })
        .map_err(|e| AppError::new("WEBVIEW_UNAVAILABLE", e.to_string()))?;
        let result = tokio::time::timeout(timeout, rx)
            .await
            .map_err(|_| AppError::new("WEBVIEW_TIMEOUT", "CDP 调用超时"))?
            .map_err(|_| AppError::new("WEBVIEW_CDP", "CDP 调用通道已关闭"))?
            .map_err(|e| AppError::new("WEBVIEW_CDP", e))?;
        serde_json::from_str(&result)
            .map_err(|e| AppError::new("WEBVIEW_CDP", format!("CDP 返回解析失败：{e}")))
    }
}

/// 面板 webview 当前页面 URL（供去重导航判断；无面板或后端未就绪时为 None）。
/// 经已注册的 `Arc<WebView2Backend>` 取桥，不再依赖单独注册的 bridge 状态。
pub(crate) fn panel_current_url(app: &tauri::AppHandle) -> Option<String> {
    app.try_state::<Arc<WebView2Backend>>()
        .and_then(|backend| backend.bridge().current.lock().unwrap().clone())
}

/// 面板「忽略证书错误」开关当前状态（仅 Windows；后端未就绪时为 None）。
/// 经已注册的 `Arc<WebView2Backend>` 取桥，不再依赖单独注册的 bridge 状态。
pub(crate) fn certificate_errors_flag(app: &tauri::AppHandle) -> Option<bool> {
    app.try_state::<Arc<WebView2Backend>>()
        .map(|backend| backend.bridge().ignore_certificate_errors())
}

/// 导航白名单（契约层 + 应用内部地址防护）；`about:blank` 仅用于面板初始化。
fn check_url(url: &str) -> AppResult<()> {
    if !is_allowed_url(url) {
        return Err(AppError::new(
            "URL_FORBIDDEN",
            format!("仅允许 http/https/about:blank 导航地址，已拒绝：{url}"),
        ));
    }
    if url != "about:blank" {
        crate::web_panel::validated_url(url).map_err(|e| AppError::new("URL_FORBIDDEN", e))?;
    }
    Ok(())
}

/// `web-panel-agent-open` 事件载荷：URL 加发起会话（未知时为 null，前端回退当前会话归属）。
fn agent_open_payload(url: &str, session_id: Option<&str>) -> Value {
    json!({"url": url, "sessionId": session_id})
}

/// 复位面板会话状态（webview 销毁后调用）：ref 映射、当前 URL 与最近导航结果
/// 一并失效，重建后的页面从干净状态开始。
fn reset_panel_state(
    refs: &mut HashMap<String, String>,
    current: &mut Option<String>,
    last_nav: &mut Option<NavOutcome>,
) {
    refs.clear();
    current.take();
    last_nav.take();
}

/// 面板历史导航动作 → 命令契约。
fn history_command(action: &str) -> AppResult<BrowserCommand> {
    Ok(match action {
        "back" => BrowserCommand::Back,
        "forward" => BrowserCommand::Forward,
        "reload" => BrowserCommand::Reload,
        other => {
            return Err(AppError::new(
                "TOOL_ARGUMENTS",
                format!("无效的面板导航动作：{other}"),
            ));
        }
    })
}

/// 面板工具栏的后退/前进/刷新：与模型命令共用同一后端路径（ref 映射一致失效）。
pub(crate) async fn panel_history(app: &tauri::AppHandle, action: &str) -> Result<(), String> {
    let Some(backend) = app.try_state::<Arc<WebView2Backend>>() else {
        return Err("可视浏览器后端未就绪".into());
    };
    if app.get_webview(crate::web_panel::LABEL).is_none() {
        return Err("网页面板尚未打开".into());
    }
    let command = history_command(action).map_err(|e| e.message)?;
    backend
        .execute(command)
        .await
        .map(|_| ())
        .map_err(|e| e.message)
}

/// 注册面板 webview 的监听：加载状态/当前 URL、前进后退可用性、ESC 关闭；
/// 同时禁用右键菜单与浏览器快捷键（同主窗口处理，避免 F5 绕过 ref 失效逻辑）。
pub(crate) fn register_panel_listeners(view: &tauri::Webview, bridge: Arc<BrowserBridge>) {
    let result = view.with_webview(move |platform| {
        let apply = || -> windows::core::Result<()> {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
                COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW,
                COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
            };
            use windows::core::Interface;

            let controller = platform.controller();
            let core = unsafe { controller.CoreWebView2()? };
            let settings = unsafe { core.Settings()? };
            unsafe {
                settings.SetAreDefaultContextMenusEnabled(false)?;
            }
            if let Ok(settings3) =
                settings
                    .cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3>()
            {
                unsafe {
                    settings3.SetAreBrowserAcceleratorKeysEnabled(false)?;
                }
            }
            // 导航完成：推进 watch 计数（等待器）、清 ref 映射、下发加载状态与当前 URL。
            let nav_bridge = bridge.clone();
            let nav_handler = webview2_com::NavigationCompletedEventHandler::create(Box::new(
                move |core, args| {
                    if let Some(args) = args {
                        let mut success = windows::core::BOOL::default();
                        let ok =
                            unsafe { args.IsSuccess(&mut success) }.is_ok() && success.as_bool();
                        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
                        let report = ok
                            || (unsafe { args.WebErrorStatus(&mut status) }.is_ok()
                                && status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED);
                        if report {
                            let next = nav_bridge.nav_current() + 1;
                            let _ = nav_bridge.nav_tx.send(next);
                            nav_bridge.refs.lock().unwrap().clear();
                            let url = core.as_ref().and_then(source_url);
                            *nav_bridge.current.lock().unwrap() = url.clone();
                            *nav_bridge.last_nav.lock().unwrap() = Some(NavOutcome {
                                success: ok,
                                error_status: status.0,
                            });
                            // 载荷带导航归属：命令执行窗口内的导航按发起会话写桶；
                            // 窗口外（用户手动导航）为 null，前端归属当前展示会话。
                            let owner = nav_bridge.active_session.lock().unwrap().clone();
                            let _ = tauri::Emitter::emit_to(
                                &nav_bridge.app,
                                "main",
                                "web-panel-load-status",
                                (ok, url, owner),
                            );
                        }
                    }
                    Ok(())
                },
            ));
            let mut nav_token = 0;
            unsafe {
                core.add_NavigationCompleted(&nav_handler, &mut nav_token)?;
            }
            // 历史变化：下发前进/后退可用性（工具栏禁用态）。
            let history_app = bridge.app.clone();
            let history_handler =
                webview2_com::HistoryChangedEventHandler::create(Box::new(move |core, _| {
                    if let Some(core) = core {
                        let (mut back, mut forward) = (
                            windows::core::BOOL::default(),
                            windows::core::BOOL::default(),
                        );
                        unsafe {
                            let _ = core.CanGoBack(&mut back);
                            let _ = core.CanGoForward(&mut forward);
                        }
                        let _ = tauri::Emitter::emit_to(
                            &history_app,
                            "main",
                            "web-panel-history",
                            (back.as_bool(), forward.as_bool()),
                        );
                    }
                    Ok(())
                }));
            let mut history_token = 0;
            unsafe {
                core.add_HistoryChanged(&history_handler, &mut history_token)?;
            }
            // ESC 关闭面板（全局单实例语义，事件不再携带代际）。
            let escape_app = bridge.app.clone();
            let escape_handler = webview2_com::AcceleratorKeyPressedEventHandler::create(Box::new(
                move |_core, args| {
                    if let Some(args) = args {
                        let mut key = 0;
                        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
                        if unsafe { args.VirtualKey(&mut key) }.is_ok()
                            && unsafe { args.KeyEventKind(&mut kind) }.is_ok()
                            && key == 27
                            && kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        {
                            unsafe {
                                args.SetHandled(true)?;
                            }
                            let _ = tauri::Emitter::emit_to(
                                &escape_app,
                                "main",
                                "web-panel-close-request",
                                (),
                            );
                        }
                    }
                    Ok(())
                },
            ));
            let mut escape_token = 0;
            unsafe {
                controller.add_AcceleratorKeyPressed(&escape_handler, &mut escape_token)?;
            }
            // 证书错误：开关打开时放行当次请求（事件每次实时读开关，切换即时生效）。
            // 需要 WebView2 Runtime ≥ 1.0.2210.55；旧运行时 cast 失败仅记日志，其余功能不受影响。
            let cert_bridge = bridge.clone();
            let cert_handler = webview2_com::ServerCertificateErrorDetectedEventHandler::create(
                Box::new(move |_core, args| {
                    if let Some(args) = args
                        && cert_bridge.ignore_certificate_errors()
                    {
                        unsafe {
                            args.SetAction(
                                COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW,
                            )?;
                        }
                    }
                    Ok(())
                }),
            );
            match core.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_14>() {
                Ok(core14) => {
                    let mut cert_token = 0;
                    unsafe {
                        core14
                            .add_ServerCertificateErrorDetected(&cert_handler, &mut cert_token)?;
                    }
                }
                Err(error) => tracing::warn!(
                    "WebView2 运行时过旧（需 1.0.2210.55+），忽略证书错误不可用：{error}"
                ),
            }
            Ok(())
        };
        if let Err(error) = apply() {
            tracing::warn!("面板事件监听注册失败：{error}");
        }
    });
    if let Err(error) = result {
        tracing::warn!("无法访问面板 webview：{error}");
    }
}

/// 同文档导航判定：scheme/host/port/path/query 相同、仅 fragment 不同。
/// 这类变化（如 reveal.js 的 `#/N` 翻页、同文档历史穿梭）Chromium 不发
/// `NavigationCompleted`，等该事件必然白等满 `LOAD_TIMEOUT`。
fn fragment_only_change(current: Option<&str>, target: &str) -> bool {
    let Some(current) = current else {
        return false;
    };
    let (Ok(current), Ok(target)) = (tauri::Url::parse(current), tauri::Url::parse(target)) else {
        return false;
    };
    current.scheme() == target.scheme()
        && current.host_str() == target.host_str()
        && current.port_or_known_default() == target.port_or_known_default()
        && current.path() == target.path()
        && current.query() == target.query()
        && current.fragment() != target.fragment()
}

/// 探针确认同文档导航已生效：
/// - 目标已知：页面地址已等于目标
/// - 目标未知（后退/前进/刷新）：地址已切换，且只发生在 fragment 上
fn probe_confirms_navigation(previous: Option<&str>, target: Option<&str>, probed: &str) -> bool {
    match target {
        Some(target) => probed == target,
        None => previous.is_some_and(|previous| {
            previous != probed && fragment_only_change(Some(previous), probed)
        }),
    }
}

/// `COREWEBVIEW2_WEB_ERROR_STATUS` → 可读描述（导航失败信息用）。
fn describe_web_error_status(status: i32) -> String {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    let text = if status == COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID.0 {
        "证书无效（自签名或不受信任的证书）"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED.0 {
        "证书已过期"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT.0 {
        "证书域名不匹配"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED.0 {
        "证书已被吊销"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED.0 {
        "域名无法解析"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT.0 {
        "无法连接服务器"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED.0 {
        "连接被中止"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET.0 {
        "连接被重置"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT.0 {
        "连接超时"
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE.0 {
        "服务器不可达"
    } else {
        "未知错误"
    };
    format!("{text}（WebErrorStatus {status}）")
}

/// 读取当前页面 URL（COM 分配的字符串用后须释放）。
fn source_url(
    core: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
) -> Option<String> {
    unsafe {
        let mut href = windows::core::PWSTR::null();
        core.Source(&mut href).ok()?;
        if href.is_null() {
            return None;
        }
        let url = href.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(href.as_ptr().cast()));
        url
    }
}

/// WebView2 可视后端：`execute` 内部经 [`BrowserBridge`] 在主线程驱动面板 webview。
pub struct WebView2Backend {
    bridge: Arc<BrowserBridge>,
    screenshots_dir: PathBuf,
    counter: AtomicU64,
}

impl WebView2Backend {
    fn new(bridge: Arc<BrowserBridge>, screenshots_dir: PathBuf) -> Self {
        Self {
            bridge,
            screenshots_dir,
            counter: AtomicU64::new(0),
        }
    }

    /// 面板桥（面板命令经已注册的后端状态取用，避免依赖独立注册的全局状态）。
    pub(crate) fn bridge(&self) -> Arc<BrowserBridge> {
        self.bridge.clone()
    }

    async fn page_info(&self) -> AppResult<(String, String)> {
        let value = self
            .bridge
            .cdp(
                "Runtime.evaluate",
                json!({
                    "expression": "JSON.stringify({url: location.href, title: document.title})",
                    "returnByValue": true
                }),
                CALL_TIMEOUT,
            )
            .await?;
        let parsed: Value = value["result"]["value"]
            .as_str()
            .and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or(Value::Null);
        Ok((
            parsed["url"].as_str().unwrap_or_default().to_string(),
            parsed["title"].as_str().unwrap_or_default().to_string(),
        ))
    }

    /// 导航后读页面信息：导航未确认完成时把 CDP 失败归为 `NAVIGATION_TIMEOUT`，
    /// 避免「导航没落地」被误报成「CDP 调用超时」（历史日志里两者无法区分）。
    async fn page_info_after_nav(&self, confirmed: bool) -> AppResult<(String, String)> {
        match self.page_info().await {
            Ok(info) => Ok(info),
            Err(error) if !confirmed => Err(AppError::new(
                "NAVIGATION_TIMEOUT",
                format!(
                    "导航未在 {}s 内确认完成，且页面信息读取失败：{}",
                    LOAD_TIMEOUT.as_secs(),
                    error.message
                ),
            )),
            Err(error) => Err(error),
        }
    }

    async fn collect(&self) -> AppResult<SnapshotView> {
        let value = self
            .bridge
            .cdp(
                "Runtime.evaluate",
                json!({"expression": COLLECT_JS, "returnByValue": true}),
                CALL_TIMEOUT,
            )
            .await?;
        if let Some(exception) = value.get("exceptionDetails") {
            return Err(AppError::new(
                "SNAPSHOT_FAILED",
                describe_exception(exception),
            ));
        }
        let text = value["result"]["value"]
            .as_str()
            .ok_or_else(|| AppError::new("SNAPSHOT_FAILED", "页面快照收集返回为空"))?;
        let raw: Vec<RawElement> = serde_json::from_str(text)
            .map_err(|e| AppError::new("SNAPSHOT_FAILED", format!("快照解析失败：{e}")))?;
        let (url, title) = self.page_info().await?;
        *self.bridge.refs.lock().unwrap() = raw
            .iter()
            .map(|e| (e.r#ref.clone(), e.locator.clone()))
            .collect();
        let elements = raw
            .into_iter()
            .map(|e| ElementInfo {
                r#ref: e.r#ref,
                role: e.role,
                tag: e.tag,
                name: e.name,
                value: e.value,
            })
            .collect();
        Ok(SnapshotView {
            url,
            title,
            elements,
        })
    }

    async fn locate(&self, reference: &str) -> AppResult<Located> {
        let locator = {
            let refs = self.bridge.refs.lock().unwrap();
            refs.get(reference).cloned()
        };
        let Some(locator) = locator else {
            return Err(AppError::new(
                "REF_STALE",
                format!("未知或已失效的元素引用 {reference}；请先执行 browser_snapshot"),
            ));
        };
        let encoded = serde_json::to_string(&locator)
            .map_err(|e| AppError::new("INTERNAL", e.to_string()))?;
        let expression = format!("{LOCATE_JS}({encoded})");
        let value = self
            .bridge
            .cdp(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true}),
                CALL_TIMEOUT,
            )
            .await?;
        if let Some(exception) = value.get("exceptionDetails") {
            return Err(AppError::new(
                "LOCATE_FAILED",
                describe_exception(exception),
            ));
        }
        let located: Option<Located> = value["result"]["value"]
            .as_str()
            .and_then(|t| serde_json::from_str(t).ok());
        located.ok_or_else(|| {
            AppError::new(
                "REF_STALE",
                format!("元素 {reference} 已不在当前页面；请重新执行 browser_snapshot"),
            )
        })
    }

    async fn navigate(&self, url: &str) -> AppResult<CommandOutcome> {
        check_url(url)?;
        // 在面板创建/导航发起前采样导航计数与当前地址：前者避免错过
        // NavigationCompleted，后者用于判定同文档导航。
        let before = self.bridge.nav_current();
        let previous = self.bridge.current.lock().unwrap().clone();
        let (view, demand) = self.bridge.ensure_webview(Some(url)).await?;
        if demand == NavDemand::Issue {
            // 工具导航走 WebView2 普通导航层：证书错误才会触发
            // ServerCertificateErrorDetected（CDP 发起的导航不走该事件）。
            let target = tauri::Url::parse(url)
                .map_err(|e| AppError::new("URL_FORBIDDEN", e.to_string()))?;
            view.navigate(target)
                .map_err(|e| AppError::new("NAVIGATION_FAILED", e.to_string()))?;
        }
        let confirmed = if demand == NavDemand::OnTarget {
            true
        } else {
            self.bridge
                .settle_navigation(before, previous.as_deref(), Some(url))
                .await?
        };
        let (current, title) = self.page_info_after_nav(confirmed).await?;
        Ok(CommandOutcome {
            summary: format!("已打开 {current}（{title}）"),
            ..Default::default()
        })
    }

    async fn go_history(&self, offset: i64) -> AppResult<CommandOutcome> {
        let label = if offset < 0 {
            "已后退到"
        } else {
            "已前进到"
        };
        self.bridge.ensure_webview(None).await?;
        let before = self.bridge.nav_current();
        let previous = self.bridge.current.lock().unwrap().clone();
        // 历史导航同样走普通导航层（COM GoBack/GoForward），与证书放行语义一致。
        let moved = self
            .bridge
            .with_core(move |core| {
                let (mut back, mut forward) = (
                    windows::core::BOOL::default(),
                    windows::core::BOOL::default(),
                );
                unsafe {
                    core.CanGoBack(&mut back)?;
                    core.CanGoForward(&mut forward)?;
                }
                let can = if offset < 0 {
                    back.as_bool()
                } else {
                    forward.as_bool()
                };
                if !can {
                    return Ok(false);
                }
                unsafe {
                    if offset < 0 {
                        core.GoBack()?;
                    } else {
                        core.GoForward()?;
                    }
                }
                Ok(true)
            })
            .await?;
        if !moved {
            return Err(AppError::new(
                "NAVIGATION_END",
                if offset < 0 {
                    "没有可后退的历史记录"
                } else {
                    "没有可前进的历史记录"
                },
            ));
        }
        let confirmed = self
            .bridge
            .settle_navigation(before, previous.as_deref(), None)
            .await?;
        let (current, title) = self.page_info_after_nav(confirmed).await?;
        Ok(CommandOutcome {
            summary: format!("{label} {current}（{title}）"),
            ..Default::default()
        })
    }

    async fn reload(&self) -> AppResult<CommandOutcome> {
        let (view, _) = self.bridge.ensure_webview(None).await?;
        let before = self.bridge.nav_current();
        let previous = self.bridge.current.lock().unwrap().clone();
        view.reload()
            .map_err(|e| AppError::new("NAVIGATION_FAILED", e.to_string()))?;
        let confirmed = self
            .bridge
            .settle_navigation(before, previous.as_deref(), None)
            .await?;
        let (current, title) = self.page_info_after_nav(confirmed).await?;
        Ok(CommandOutcome {
            summary: format!("已刷新 {current}（{title}）"),
            ..Default::default()
        })
    }

    async fn click(&self, reference: &str) -> AppResult<CommandOutcome> {
        self.bridge.ensure_webview(None).await?;
        let target = self.locate(reference).await?;
        let before = self.bridge.nav_current();
        dispatch_click(&self.bridge, center(target)).await?;
        // 点击可能触发导航：短暂窗口内命中则使 ref 映射失效。
        if self
            .bridge
            .wait_navigation(before, CLICK_NAVIGATION_WINDOW)
            .await
        {
            self.bridge.refs.lock().unwrap().clear();
        }
        let snapshot = self.collect().await?;
        Ok(CommandOutcome {
            summary: format!("已点击 {reference}"),
            snapshot: Some(snapshot),
            ..Default::default()
        })
    }

    async fn type_text(
        &self,
        reference: &str,
        text: &str,
        submit: bool,
    ) -> AppResult<CommandOutcome> {
        self.bridge.ensure_webview(None).await?;
        let target = self.locate(reference).await?;
        dispatch_click(&self.bridge, center(target)).await?;
        self.bridge
            .cdp("Input.insertText", json!({"text": text}), CALL_TIMEOUT)
            .await?;
        if submit {
            press_key(&self.bridge, "Enter").await?;
        }
        let snapshot = self.collect().await?;
        Ok(CommandOutcome {
            summary: format!("已在 {reference} 输入 {} 字符", text.chars().count()),
            snapshot: Some(snapshot),
            ..Default::default()
        })
    }

    async fn press(&self, key: &str) -> AppResult<CommandOutcome> {
        self.bridge.ensure_webview(None).await?;
        press_key(&self.bridge, key).await?;
        let snapshot = self.collect().await?;
        Ok(CommandOutcome {
            summary: format!("已发送按键 {key}"),
            snapshot: Some(snapshot),
            ..Default::default()
        })
    }

    async fn screenshot(&self, full_page: bool) -> AppResult<CommandOutcome> {
        self.bridge.ensure_webview(None).await?;
        let params = if full_page {
            let metrics = self
                .bridge
                .cdp("Page.getLayoutMetrics", json!({}), SCREENSHOT_TIMEOUT)
                .await?;
            let content = &metrics["cssContentSize"];
            json!({
                "format": "png",
                "captureBeyondViewport": true,
                "clip": {"x": 0, "y": 0, "width": content["width"], "height": content["height"], "scale": 1}
            })
        } else {
            json!({"format": "png", "captureBeyondViewport": false})
        };
        let value = self
            .bridge
            .cdp("Page.captureScreenshot", params, SCREENSHOT_TIMEOUT)
            .await?;
        let data = value["data"]
            .as_str()
            .ok_or_else(|| AppError::new("SCREENSHOT_FAILED", "截图数据为空"))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| AppError::new("SCREENSHOT_FAILED", format!("截图解码失败：{e}")))?;
        let Some((width, height)) = png_size(&bytes) else {
            return Err(AppError::new("SCREENSHOT_FAILED", "截图不是合法 PNG"));
        };
        std::fs::create_dir_all(&self.screenshots_dir)
            .map_err(|e| AppError::new("SCREENSHOT_FAILED", format!("创建截图目录失败：{e}")))?;
        let stamp = chrono::Utc::now().timestamp_millis();
        let path = self.screenshots_dir.join(format!(
            "browser-{stamp}-{}.png",
            self.counter.fetch_add(1, Ordering::Relaxed)
        ));
        tokio::fs::write(&path, &bytes)
            .await
            .map_err(|e| AppError::new("SCREENSHOT_FAILED", format!("写入截图失败：{e}")))?;
        let path = path.display().to_string();
        Ok(CommandOutcome {
            summary: format!("截图已保存：{path}（{width}x{height}）"),
            screenshot: Some(ScreenshotInfo {
                path,
                width,
                height,
            }),
            ..Default::default()
        })
    }

    async fn evaluate(&self, expression: &str) -> AppResult<CommandOutcome> {
        self.bridge.ensure_webview(None).await?;
        let value = self
            .bridge
            .cdp(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true}),
                CALL_TIMEOUT,
            )
            .await?;
        if let Some(exception) = value.get("exceptionDetails") {
            return Err(AppError::new(
                "EVALUATE_FAILED",
                describe_exception(exception),
            ));
        }
        Ok(CommandOutcome {
            summary: "表达式已执行".into(),
            value: Some(value["result"]["value"].clone()),
            ..Default::default()
        })
    }
}

#[async_trait::async_trait]
impl BrowserBackend for WebView2Backend {
    fn set_active_session(&self, session_id: Option<String>) {
        self.bridge.set_active_session(session_id);
    }

    async fn execute(&self, command: BrowserCommand) -> AppResult<CommandOutcome> {
        match command {
            BrowserCommand::Navigate { url } => self.navigate(&url).await,
            BrowserCommand::Back => self.go_history(-1).await,
            BrowserCommand::Forward => self.go_history(1).await,
            BrowserCommand::Reload => self.reload().await,
            BrowserCommand::Snapshot => {
                let snapshot = self.collect().await?;
                let summary = format!("共 {} 个可交互元素", snapshot.elements.len());
                Ok(CommandOutcome {
                    summary,
                    snapshot: Some(snapshot),
                    ..Default::default()
                })
            }
            BrowserCommand::Click { r#ref } => self.click(&r#ref).await,
            BrowserCommand::Type {
                r#ref,
                text,
                submit,
            } => self.type_text(&r#ref, &text, submit).await,
            BrowserCommand::Press { key } => self.press(&key).await,
            BrowserCommand::Screenshot { full_page } => self.screenshot(full_page).await,
            BrowserCommand::Evaluate { expression } => self.evaluate(&expression).await,
            BrowserCommand::Configure {
                ignore_certificate_errors,
            } => {
                // 开关在 bridge 上，面板 webview 未创建也可设置；
                // 实际拦截靠 ServerCertificateErrorDetected 事件实时读开关。
                if let Some(enabled) = ignore_certificate_errors {
                    self.bridge.set_ignore_certificate_errors(enabled);
                }
                let state = self.bridge.ignore_certificate_errors();
                Ok(CommandOutcome {
                    summary: format!(
                        "忽略证书错误：{}（会话内有效）",
                        if state { "已开启" } else { "已关闭" }
                    ),
                    ..Default::default()
                })
            }
            BrowserCommand::Close => {
                self.bridge.refs.lock().unwrap().clear();
                Ok(CommandOutcome {
                    summary: "浏览器会话已关闭".into(),
                    ..Default::default()
                })
            }
        }
    }

    /// 面板 webview 归 UI 层所有：仅清会话状态，不销毁页面（空闲回收同样安全）。
    async fn close(&self) -> AppResult<()> {
        self.bridge.refs.lock().unwrap().clear();
        Ok(())
    }
}

/// 工厂：应用启动时构造一次，后续 `create` 始终返回同一实例（面板 webview 持久）。
pub struct WebView2Factory {
    backend: Arc<WebView2Backend>,
}

impl WebView2Factory {
    pub fn new(bridge: Arc<BrowserBridge>, screenshots_dir: PathBuf) -> Self {
        Self {
            backend: Arc::new(WebView2Backend::new(bridge, screenshots_dir)),
        }
    }

    /// 供面板工具栏命令直接访问后端（与模型命令共用实例）。
    pub fn backend(&self) -> Arc<WebView2Backend> {
        self.backend.clone()
    }
}

impl harness_browser::BackendFactory for WebView2Factory {
    fn create(&self) -> futures::future::BoxFuture<'_, AppResult<Arc<dyn BrowserBackend>>> {
        let backend = self.backend.clone();
        Box::pin(async move { Ok(backend as Arc<dyn BrowserBackend>) })
    }
}

async fn dispatch_click(bridge: &BrowserBridge, (x, y): (f64, f64)) -> AppResult<()> {
    bridge
        .cdp(
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1}),
            CALL_TIMEOUT,
        )
        .await?;
    bridge
        .cdp(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1}),
            CALL_TIMEOUT,
        )
        .await?;
    Ok(())
}

async fn press_key(bridge: &BrowserBridge, key: &str) -> AppResult<()> {
    let (key_name, code, vk) = translate_key(key).ok_or_else(|| {
        AppError::new(
            "UNSUPPORTED_KEY",
            format!("不支持的按键：{key}（支持 Enter/Tab/Escape/方向键等）"),
        )
    })?;
    let mut params = json!({
        "key": key_name,
        "code": code,
        "windowsVirtualKeyCode": vk,
        "nativeVirtualKeyCode": vk
    });
    params["type"] = json!("keyDown");
    bridge
        .cdp("Input.dispatchKeyEvent", params.clone(), CALL_TIMEOUT)
        .await?;
    params["type"] = json!("keyUp");
    bridge
        .cdp("Input.dispatchKeyEvent", params, CALL_TIMEOUT)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigate_guard_rejects_disallowed_schemes_and_internal_addresses() {
        assert!(check_url("http://localhost:5173/").is_ok());
        assert!(check_url("https://example.com/x").is_ok());
        assert!(check_url("about:blank").is_ok());
        for url in [
            "file:///C:/secret",
            "javascript:alert(1)",
            "data:text/html,x",
            "http://tauri.localhost/",
            "http://127.0.0.1:1420/",
        ] {
            let err = check_url(url).unwrap_err();
            assert_eq!(err.code, "URL_FORBIDDEN", "{url}");
        }
    }

    #[test]
    fn describe_web_error_status_reports_certificate_problem() {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID,
            COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
        };
        let text =
            describe_web_error_status(COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID.0);
        assert!(text.contains("证书无效"), "{text}");
        assert!(text.contains("WebErrorStatus"), "{text}");
        let text = describe_web_error_status(COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT.0);
        assert!(text.contains("连接超时"), "{text}");
        assert!(describe_web_error_status(-99_999).contains("未知错误"));
    }

    #[test]
    fn history_command_maps_three_actions_only() {
        assert_eq!(history_command("back").unwrap(), BrowserCommand::Back);
        assert_eq!(history_command("forward").unwrap(), BrowserCommand::Forward);
        assert_eq!(history_command("reload").unwrap(), BrowserCommand::Reload);
        assert_eq!(history_command("home").unwrap_err().code, "TOOL_ARGUMENTS");
    }

    #[test]
    fn agent_open_payload_carries_url_and_optional_session() {
        assert_eq!(
            agent_open_payload("https://example.com/", Some("s1")),
            json!({"url": "https://example.com/", "sessionId": "s1"})
        );
        assert_eq!(
            agent_open_payload("https://example.com/", None),
            json!({"url": "https://example.com/", "sessionId": null})
        );
    }

    #[test]
    fn fragment_only_change_detects_hash_navigation() {
        let page = "http://localhost:8099/index.html#/2";
        assert!(fragment_only_change(
            Some(page),
            "http://localhost:8099/index.html#/3"
        ));
        assert!(fragment_only_change(
            Some(page),
            page.split('#').next().unwrap()
        ));
        // 同址重复导航不是同文档变化（由 OnTarget 去重处理）。
        assert!(!fragment_only_change(Some(page), page));
        // 路径、查询、端口、协议不同都是跨文档导航。
        assert!(!fragment_only_change(
            Some(page),
            "http://localhost:8099/other.html#/3"
        ));
        assert!(!fragment_only_change(
            Some(page),
            "http://localhost:8099/index.html?v=2#/3"
        ));
        assert!(!fragment_only_change(
            Some(page),
            "http://localhost:9000/index.html#/3"
        ));
        assert!(!fragment_only_change(
            Some(page),
            "https://localhost:8099/index.html#/3"
        ));
        // 没有上一页（首次创建）与不可解析地址都不按同文档处理。
        assert!(!fragment_only_change(None, page));
        assert!(!fragment_only_change(Some("about:blank"), page));
        assert!(!fragment_only_change(Some(page), "data:text/html,x"));
    }

    #[test]
    fn probe_confirms_only_same_document_moves() {
        let page = "http://localhost:8099/index.html#/2";
        let target = "http://localhost:8099/index.html#/3";
        // 目标已知：地址等于目标才算落地。
        assert!(probe_confirms_navigation(Some(page), Some(target), target));
        assert!(!probe_confirms_navigation(Some(page), Some(target), page));
        // 目标未知（后退/前进）：只有 fragment 位移算同文档穿梭。
        assert!(probe_confirms_navigation(
            Some(page),
            None,
            "http://localhost:8099/index.html#/6"
        ));
        assert!(!probe_confirms_navigation(Some(page), None, page));
        assert!(!probe_confirms_navigation(
            Some(page),
            None,
            "http://localhost:8099/other.html"
        ));
        assert!(!probe_confirms_navigation(None, None, page));
    }

    #[test]
    fn reset_panel_state_clears_refs_current_and_last_nav() {
        let mut refs = HashMap::from([("r1".to_string(), "div".to_string())]);
        let mut current = Some("https://example.com/".to_string());
        let mut last_nav = Some(NavOutcome {
            success: false,
            error_status: -1,
        });
        reset_panel_state(&mut refs, &mut current, &mut last_nav);
        assert!(refs.is_empty());
        assert!(current.is_none());
        assert!(last_nav.is_none());
    }
}
