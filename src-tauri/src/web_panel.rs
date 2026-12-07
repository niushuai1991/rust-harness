use std::sync::Arc;
use std::time::Duration;

use harness_runtime::Runtime;
use tauri::{
    LogicalPosition, LogicalSize, Manager, WebviewUrl,
    webview::{NewWindowResponse, WebviewBuilder},
};
use tauri_plugin_opener::OpenerExt;

pub(crate) const LABEL: &str = "session-link-web";

/// 「忽略证书错误」用户偏好的 KV 键（跨重启保留；agent 经 browser_configure
/// 的修改是会话级，不写此键）。
pub(crate) const IGNORE_CERTIFICATE_ERRORS_KEY: &str = "web_panel.ignore_certificate_errors";

/// 面板创建耗时告警阈值：`add_child` 在主线程同步等待 WebView2 controller
/// 就绪，期间事件循环不泵消息、整个窗口不响应（历史故障：首次创建阻塞约
/// 5 分钟，期间界面冻结且 browser_* 全部超时）。
const SLOW_CREATION_WARN: Duration = Duration::from_secs(2);

/// 面板创建耗时超过阈值时的告警文本（未超过返回 None）。
fn creation_delay_warning(elapsed: Duration) -> Option<String> {
    (elapsed >= SLOW_CREATION_WARN).then(|| {
        format!(
            "网页面板创建耗时 {:.1}s（阈值 {}s）：期间主线程被 WebView2 创建阻塞，界面无响应",
            elapsed.as_secs_f64(),
            SLOW_CREATION_WARN.as_secs()
        )
    })
}

/// 记录面板创建耗时：超阈值告警，其余落 debug 日志，便于事后核对创建代价。
fn report_creation_elapsed(elapsed: Duration) {
    match creation_delay_warning(elapsed) {
        Some(warning) => tracing::warn!("{warning}"),
        None => tracing::debug!("网页面板创建耗时 {}ms", elapsed.as_millis()),
    }
}

pub(crate) fn external_url(raw: &str) -> Result<tauri::Url, String> {
    let url = tauri::Url::parse(raw).map_err(|_| "无效的网址".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("仅支持 HTTP 和 HTTPS 网址".into());
    }
    Ok(url)
}

pub(crate) fn validated_url(raw: &str) -> Result<tauri::Url, String> {
    // about:blank 仅作为可视浏览器后端的初始页（契约白名单允许）。
    if raw == "about:blank" {
        return tauri::Url::parse(raw).map_err(|_| "无效的网址".to_string());
    }
    let url = external_url(raw)?;
    let host = url.host_str().unwrap_or_default();
    if host.ends_with(".localhost")
        || (host == "127.0.0.1" && url.port_or_known_default() == Some(1420))
    {
        return Err("不能在网页面板中打开应用内部地址".into());
    }
    Ok(url)
}

#[tauri::command]
#[specta::specta]
pub async fn open_external_link(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let url = external_url(&url)?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// 打开（或复用）面板 webview 并导航到 `url`：已存在时不重建，仅导航。
/// 供 `web_panel_open` 命令与可视浏览器后端的 `ensure_webview` 共用。
pub(crate) async fn create_panel_webview(
    app: &tauri::AppHandle,
    url: &str,
) -> Result<tauri::Webview, String> {
    let parsed = validated_url(url)?;
    if let Some(view) = app.get_webview(LABEL) {
        // 目标与当前页一致时不再导航：前端挂载与 agent 首开回环会对同一 URL
        // 重复调用，重复导航会造成双重加载。
        #[cfg(windows)]
        if crate::browser_backend::panel_current_url(app).as_deref() == Some(url) {
            return Ok(view);
        }
        view.navigate(parsed).map_err(|e| e.to_string())?;
        return Ok(view);
    }
    let window = app.get_window("main").ok_or("找不到主窗口")?;
    let handle = app.clone();
    // 先以 about:blank 创建：创建即导航会让首次导航的证书错误等事件发生在
    // 事件监听注册之前，导致首航放行失效；注册完成后再导航到目标地址。
    let initial = validated_url("about:blank").expect("about:blank 是合法网址");
    let builder = WebviewBuilder::new(LABEL, WebviewUrl::External(initial))
        .on_navigation(|url| validated_url(url.as_str()).is_ok())
        .on_new_window(move |url, _| {
            if validated_url(url.as_str()).is_ok() {
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(webview) = handle.get_webview(LABEL) {
                        let _ = webview.navigate(url);
                    }
                });
            }
            NewWindowResponse::Deny
        });
    let started = std::time::Instant::now();
    let view = window
        .add_child(
            builder,
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(1.0, 1.0),
        )
        .map_err(|e| e.to_string())?;
    report_creation_elapsed(started.elapsed());
    view.hide().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    match app.try_state::<Arc<crate::browser_backend::WebView2Backend>>() {
        Some(backend) => {
            crate::browser_backend::register_panel_listeners(&view, backend.bridge());
        }
        None => tracing::warn!("可视浏览器后端未就绪，跳过面板事件监听"),
    }
    view.navigate(parsed).map_err(|e| e.to_string())?;
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn web_panel_open(app: tauri::AppHandle, url: String) -> Result<(), String> {
    create_panel_webview(&app, &url).await.map(|_| ())
}

#[tauri::command]
#[specta::specta]
pub async fn web_panel_bounds(
    app: tauri::AppHandle,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    visible: bool,
) -> Result<(), String> {
    let Some(view) = app.get_webview(LABEL) else {
        return Ok(());
    };
    if ![x, y, width, height].iter().all(|n| n.is_finite()) || width < 0.0 || height < 0.0 {
        return Err("无效的网页视图尺寸".into());
    }
    if visible && width > 0.0 && height > 0.0 {
        view.set_position(LogicalPosition::new(x, y))
            .map_err(|e| e.to_string())?;
        view.set_size(LogicalSize::new(width, height))
            .map_err(|e| e.to_string())?;
        view.show().map_err(|e| e.to_string())?;
    } else {
        view.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 关闭并销毁面板 webview（前端「网页」标签的关闭按钮触发）：页面占用的
/// 渲染进程与 GPU 资源随之释放；再次打开时经 `create_panel_webview` 重建。
/// 销毁后面板会话状态（ref 映射、当前 URL、最近导航）一并复位。
#[tauri::command]
#[specta::specta]
pub async fn web_panel_close(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(view) = app.get_webview(LABEL) {
        view.close().map_err(|e| e.to_string())?;
    }
    if let Some(backend) = app.try_state::<Arc<crate::browser_backend::WebView2Backend>>() {
        backend.bridge().reset_session_state();
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn web_panel_history(app: tauri::AppHandle, action: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        crate::browser_backend::panel_history(&app, &action).await
    }
    #[cfg(not(windows))]
    {
        let _ = (app, action);
        Err("网页面板历史导航仅支持 Windows".into())
    }
}

/// 读取面板「忽略证书错误」开关当前状态（Windows 可视后端）。
#[tauri::command]
#[specta::specta]
pub async fn web_panel_ignore_certificate_errors(app: tauri::AppHandle) -> Result<bool, String> {
    #[cfg(windows)]
    {
        crate::browser_backend::certificate_errors_flag(&app)
            .ok_or_else(|| "可视浏览器后端未就绪".into())
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("忽略证书错误仅支持 Windows".into())
    }
}

/// 设置面板「忽略证书错误」开关：改后端当前值（广播前端事件）并持久化用户偏好。
/// 开启后已失败的页面需重新加载才会生效（前端在切换成功后自动刷新一次）。
#[tauri::command]
#[specta::specta]
pub async fn web_panel_set_ignore_certificate_errors(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<Runtime>>,
    enabled: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let backend = app
            .try_state::<Arc<crate::browser_backend::WebView2Backend>>()
            .ok_or("可视浏览器后端未就绪")?;
        backend.bridge().set_ignore_certificate_errors(enabled);
        state
            .store
            .set(IGNORE_CERTIFICATE_ERRORS_KEY, &serde_json::json!(enabled))
            .await
            .map_err(|e| e.message)?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state, enabled);
        Err("忽略证书错误仅支持 Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creation_delay_warning_only_above_threshold() {
        let just_below = SLOW_CREATION_WARN - Duration::from_millis(1);
        assert!(creation_delay_warning(just_below).is_none());
        let warning = creation_delay_warning(SLOW_CREATION_WARN).expect("阈值处应告警");
        assert!(warning.contains("阻塞"), "{warning}");
        assert!(warning.contains("2s"), "{warning}");
        let slow = creation_delay_warning(Duration::from_secs(300)).expect("5 分钟应告警");
        assert!(slow.contains("300.0s"), "{slow}");
    }
}
