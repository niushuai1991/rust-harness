//! 手机远程控制中转服务：配对、透传、前端产物缓存与手机页面托管。
pub mod dist;
pub mod hub;
pub mod web;
pub mod ws;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::routing::get;

/// 全局共享状态：房间 hub 与前端静态目录。
#[derive(Clone)]
pub struct AppState {
    pub hub: Arc<hub::Hub>,
    /// 前端构建产物目录；None 表示仅依赖内嵌产物（`embed-dist` 特性）。
    pub web_root: Option<PathBuf>,
}

/// 组装路由：WS 升级端点 + SPA 静态回退。
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/ws", get(ws::ws_route))
        .fallback(web::static_route)
        .with_state(state)
}

/// 监听并常驻服务；返回仅代表监听失败。
pub async fn serve(bind: SocketAddr, web_root: Option<PathBuf>) -> std::io::Result<()> {
    let hub = Arc::new(hub::Hub::new(hub::HubConfig::default()));
    hub.spawn_sweeper();
    let app = router(AppState { hub, web_root });
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!("中转服务监听 {bind}");
    axum::serve(listener, app).await
}
