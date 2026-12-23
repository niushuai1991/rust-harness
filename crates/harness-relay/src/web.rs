//! 前端页面托管：显式 `--web-root` 磁盘目录优先，其次房间内桌面推送的前端产物缓存，
//! 再次编译期内嵌构建产物（`embed-dist` 特性），最后内建提示/引导页。
//! SPA 路由回退 index.html。
use std::path::Path;
use std::sync::Arc;

use axum::extract::Request;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};

use crate::AppState;
use crate::dist::DistCache;

/// 编译期内嵌的前端构建产物（仓库根 `dist/`，构建顺序见 crate README）。
#[cfg(feature = "embed-dist")]
static EMBEDDED: include_dir::Dir = include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../dist");

/// 承载房间 token 的 Cookie 名：手机从带凭据路径加载页面后，后续静态资源
/// （hash 文件名的 assets 等）不带路径凭据，靠同源 Cookie 定位房间缓存。
const ROOM_COOKIE: &str = "rh_room";

pub async fn static_route(State(state): State<AppState>, request: Request) -> Response {
    let (parts, _body) = request.into_parts();
    serve(&state, &parts.headers, parts.uri.path()).await
}

/// 单次静态请求的定位结果。
struct Target {
    /// 房间 token：来自路径凭据（`/connect/<token>`、`/pair/<code>`）或 Cookie。
    room_token: Option<String>,
    /// 路径凭据且房间缓存命中时回写的 Cookie（HttpOnly，等同房间凭据的暴露面）。
    set_cookie: Option<String>,
    /// 房间缓存与磁盘目录内的资源相对路径；路径非法（含 `..`）时为 None。
    resource: Option<String>,
}

/// 单次静态请求的完整回落链：磁盘目录 → 房间缓存 → 内嵌产物 → 提示/引导页。
async fn serve(state: &AppState, headers: &HeaderMap, request_path: &str) -> Response {
    let target = resolve_target(state, headers, request_path);
    let Some(resource) = target.resource.as_deref() else {
        return not_found();
    };
    if let Some(root) = state.web_root.as_deref() {
        if let Some(bytes) = read_disk(root, resource).await {
            return bytes_response(resource, bytes);
        }
        // 目录里连 index.html 都没有时回落缓存、内嵌与提示页；否则按 SPA 语义回退。
        let has_index = tokio::fs::metadata(root.join("index.html"))
            .await
            .map(|m| m.is_file())
            .unwrap_or(false);
        if !has_index {
            if let Some(response) = serve_cache_or_embedded(state, &target) {
                return with_cookie(response, target.set_cookie);
            }
            return missing_web_root(root).await;
        }
        if Path::new(resource).extension().is_none()
            && let Some(bytes) = read_disk(root, "index.html").await
        {
            return bytes_response("index.html", bytes);
        }
        return not_found();
    }
    if let Some(response) = serve_cache_or_embedded(state, &target) {
        return with_cookie(response, target.set_cookie);
    }
    missing_page(request_path).await
}

/// 解析房间凭据与缓存内资源路径。
///
/// 凭据优先级：路径中的 token/配对码 → Cookie。`/pair/<code>` 只做只读解析
/// （不消费配对码，配对码的生命周期仍由 WS 握手管理）。
fn resolve_target(state: &AppState, headers: &HeaderMap, request_path: &str) -> Target {
    let segments: Vec<&str> = request_path.split('/').filter(|s| !s.is_empty()).collect();
    let from_path: Option<String> = match segments.as_slice() {
        ["connect", token, ..] => Some((*token).to_string()),
        ["pair", code, ..] => state.hub.token_for_pair(code),
        _ => None,
    };
    let room_token = from_path.clone().or_else(|| cookie_token(headers));
    let cache = room_token
        .as_deref()
        .and_then(|token| state.hub.dist_cache(token));
    let set_cookie = match (&from_path, &cache) {
        (Some(token), Some(_)) => Some(cookie_value(token)),
        _ => None,
    };
    let resource = match segments.as_slice() {
        ["connect", _] | ["pair", _] => Some("index.html".to_string()),
        ["connect", _, rest @ ..] | ["pair", _, rest @ ..] if !rest.is_empty() => {
            let joined = rest.join("/");
            (joined.split('/').all(|segment| segment != "..")).then_some(joined)
        }
        _ => normalize(request_path),
    };
    Target {
        room_token,
        set_cookie,
        resource,
    }
}

/// 房间缓存命中后按资源名服务；缓存内 SPA 路由回 index.html，
/// 带扩展名的缺失文件不回退（页面与缓存版本自洽，错配直接 404 暴露问题）。
fn serve_cache_or_embedded(state: &AppState, target: &Target) -> Option<Response> {
    if let Some(token) = target.room_token.as_deref()
        && let Some(cache) = state.hub.dist_cache(token)
    {
        // 缓存存在：资源缺失直接 404，不回落内嵌产物（避免页面与资源版本错配）。
        let resource = target.resource.as_deref()?;
        return Some(serve_cached(&cache, resource).unwrap_or_else(not_found));
    }
    // 无缓存可定位（首次部署、旧桌面未推送、缓存尚未送达）：回落内嵌产物。
    serve_embedded(target.resource.as_deref()?)
}

fn serve_cached(cache: &Arc<DistCache>, resource: &str) -> Option<Response> {
    let (name, bytes) = match cache.files.get(resource) {
        Some(bytes) => (resource.to_string(), bytes),
        None if Path::new(resource).extension().is_none() => {
            let bytes = cache.files.get("index.html")?;
            ("index.html".to_string(), bytes)
        }
        None => return None,
    };
    let mut response = (
        [(header::CONTENT_TYPE, mime_for(Path::new(&name)))],
        bytes.clone(),
    )
        .into_response();
    // index.html 不缓存（版本切换要拉新）；hash 文件名的资源内容不变，可长缓存。
    let cache_control = if name == "index.html" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static(cache_control),
    );
    Some(response)
}

/// 从 Cookie 头提取房间 token；缺失或为空返回 None。
fn cookie_token(headers: &HeaderMap) -> Option<String> {
    let header = headers.get(header::COOKIE)?.to_str().ok()?;
    header.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        if name.trim() == ROOM_COOKIE && !value.trim().is_empty() {
            Some(value.trim().to_string())
        } else {
            None
        }
    })
}

fn cookie_value(token: &str) -> String {
    format!("{ROOM_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000")
}

fn with_cookie(mut response: Response, cookie: Option<String>) -> Response {
    if let Some(cookie) = cookie
        && let Ok(value) = header::HeaderValue::from_str(&cookie)
    {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

/// 归一化请求路径：空路径回 index.html，拒绝包含 `..` 的遍历路径。
fn normalize(request_path: &str) -> Option<String> {
    let relative = request_path.trim_start_matches('/');
    let relative = if relative.is_empty() {
        "index.html"
    } else {
        relative
    };
    if relative.split('/').any(|segment| segment == "..") {
        return None;
    }
    Some(relative.to_string())
}

/// 读磁盘文件；不存在或不是文件返回 None。
async fn read_disk(root: &Path, relative: &str) -> Option<Vec<u8>> {
    let target = root.join(relative);
    match tokio::fs::metadata(&target).await {
        Ok(metadata) if metadata.is_file() => tokio::fs::read(&target).await.ok(),
        _ => None,
    }
}

fn bytes_response(relative: &str, bytes: Vec<u8>) -> Response {
    (
        [(header::CONTENT_TYPE, mime_for(Path::new(relative)))],
        bytes,
    )
        .into_response()
}

/// 查内嵌产物；带扩展名的缺失文件不回退，SPA 路由回 index.html。
#[cfg(feature = "embed-dist")]
fn serve_embedded(relative: &str) -> Option<Response> {
    let lookup = |name: &str| {
        EMBEDDED
            .get_file(name)
            .map(|file| (mime_for(Path::new(name)), file.contents().to_vec()))
    };
    let hit = lookup(relative).or_else(|| {
        if Path::new(relative).extension().is_none() {
            lookup("index.html")
        } else {
            None
        }
    });
    hit.map(|(mime, bytes)| ([(header::CONTENT_TYPE, mime)], bytes).into_response())
}

/// 未启用 embed-dist 时没有内嵌产物。
#[cfg(not(feature = "embed-dist"))]
fn serve_embedded(_relative: &str) -> Option<Response> {
    None
}

/// 显式配置的目录缺 index.html 时的提示页：服务本身正常，指引配置构建产物目录。
async fn missing_web_root(web_root: &Path) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(format!(
            "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><body><h1>Rust Harness 中转服务</h1>\
             <p>服务正在运行，但未找到前端构建产物目录：{}</p>\
             <p>请先在仓库执行 <code>npm run build</code>，并以 <code>--web-root</code> 指向 dist 目录。</p></body></html>",
            web_root.display()
        )),
    )
        .into_response()
}

/// 凭据路径（`/connect/<token>`、`/pair/<code>`）定位不到任何页面时的提示页。
async fn missing_embedded() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(
            "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><body><h1>Rust Harness 中转服务</h1>\
             <p>服务正在运行，但没有可用的前端页面。</p>\
             <p>桌面端连接后会把前端页面推送到本服务；也可以以 <code>--features embed-dist</code> 构建内嵌产物，\
             或启动时以 <code>--web-root</code> 指向 dist 目录。</p></body></html>",
        ),
    )
        .into_response()
}

/// 无凭据路径（根地址等）的引导页：尝试用 localStorage 的房间 token 跳转，
/// 没有则提示从桌面端获取连接地址。
async fn landing_page() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(
            "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\">\
             <title>Rust Harness 手机连接</title><body><h1>Rust Harness 手机连接</h1>\
             <script>try{var t=localStorage.getItem(\"remote.room_token\");\
             if(t)location.replace(\"/connect/\"+encodeURIComponent(t));}catch(e){}</script>\
             <p>正在获取连接信息……若未自动跳转，请打开桌面端「设置 → 手机连接」里的手机连接地址，\
             或重新扫描桌面端生成的配对二维码。</p></body></html>",
        ),
    )
        .into_response()
}

/// 终端提示：凭据路径给运维提示，无凭据路径给用户引导页。
async fn missing_page(request_path: &str) -> Response {
    let segments: Vec<&str> = request_path.split('/').filter(|s| !s.is_empty()).collect();
    match segments.first() {
        Some(&"connect" | &"pair") => missing_embedded().await,
        _ => landing_page().await,
    }
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "404").into_response()
}

fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::{Hub, HubConfig};
    use std::path::PathBuf;

    async fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("relay-web-{tag}-{}", std::process::id()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        root
    }

    fn state_with(web_root: Option<PathBuf>) -> AppState {
        AppState {
            hub: Arc::new(Hub::new(HubConfig::default())),
            web_root,
        }
    }

    async fn body(response: Response) -> Vec<u8> {
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    }

    /// 造一个已推送归档的房间，返回（AppState, token）。
    fn room_with_cache() -> (AppState, String) {
        let state = state_with(None);
        let token = bind_new_device(&state);
        let data = crate::dist::build_archive(
            &[
                ("index.html", "<html>cached</html>".as_bytes()),
                ("assets/app.js", b"console.log(1)"),
            ],
            &[],
        );
        state
            .hub
            .store_dist(&token, "0.5.0", "hash-1", &data)
            .expect("push dist");
        (state, token)
    }

    /// 绑定一个桌面连接（测试用下行端立即丢弃），返回房间 token。
    fn bind_new_device(state: &AppState) -> String {
        let (tx, _rx) = tokio::sync::mpsc::channel(64);
        match state
            .hub
            .bind_device(crate::hub::Peer::new(tx), None)
            .expect("device binds")
        {
            crate::hub::BindOutcome::DeviceWaitingPair { token, .. } => token,
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[tokio::test]
    async fn spa_routes_fall_back_to_index() {
        let root = temp_root("spa").await;
        tokio::fs::write(root.join("index.html"), "<html>ok</html>")
            .await
            .unwrap();
        let state = state_with(Some(root.clone()));
        let response = serve(&state, &HeaderMap::new(), "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await, b"<html>ok</html>".as_slice());
        let missing = serve(&state, &HeaderMap::new(), "/assets/nope.js").await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    // 显式目录为空：未启用内嵌时提示页；启用内嵌时回落内嵌首页。
    #[cfg(not(feature = "embed-dist"))]
    #[tokio::test]
    async fn empty_web_root_gets_builtin_hint() {
        let root = temp_root("empty").await;
        let state = state_with(Some(root.clone()));
        let response = serve(&state, &HeaderMap::new(), "/").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    #[cfg(feature = "embed-dist")]
    #[tokio::test]
    async fn empty_web_root_falls_back_to_embedded() {
        let root = temp_root("empty-embed").await;
        let state = state_with(Some(root.clone()));
        let response = serve(&state, &HeaderMap::new(), "/").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            body(response).await,
            include_bytes!("../../../dist/index.html").as_slice()
        );
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    #[tokio::test]
    async fn traversal_is_rejected() {
        let root = temp_root("trav").await;
        tokio::fs::write(root.join("index.html"), "<html>ok</html>")
            .await
            .unwrap();
        let state = state_with(Some(root.clone()));
        let response = serve(&state, &HeaderMap::new(), "/../secret.txt").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    // 未启用内嵌且未配置目录、无缓存：凭据路径给提示页。
    #[cfg(not(feature = "embed-dist"))]
    #[tokio::test]
    async fn no_page_for_credential_path_gets_hint() {
        let state = state_with(None);
        let response = serve(&state, &HeaderMap::new(), "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    // 无凭据路径（根地址）且没有缓存与内嵌：返回引导页（跳转脚本 + 提示）。
    #[cfg(not(feature = "embed-dist"))]
    #[tokio::test]
    async fn root_path_without_page_gets_landing() {
        let state = state_with(None);
        let response = serve(&state, &HeaderMap::new(), "/").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let text = String::from_utf8(body(response).await).unwrap();
        assert!(
            text.contains("remote.room_token"),
            "引导页应尝试用 localStorage token 跳转：{text}"
        );
    }

    // 启用内嵌后，即使 build.rs 只生成了占位首页，也能返回 200。
    #[cfg(feature = "embed-dist")]
    #[tokio::test]
    async fn embedded_index_serves_without_web_root() {
        let state = state_with(None);
        let response = serve(&state, &HeaderMap::new(), "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::OK);
        let text = String::from_utf8(body(response).await).unwrap();
        assert!(text.contains("Rust Harness"), "内嵌首页应可服务：{text}");
    }

    // 显式磁盘目录优先于内嵌产物。
    #[cfg(feature = "embed-dist")]
    #[tokio::test]
    async fn explicit_web_root_wins_over_embedded() {
        let root = temp_root("prefer").await;
        tokio::fs::write(root.join("index.html"), "<html>disk</html>")
            .await
            .unwrap();
        let state = state_with(Some(root.clone()));
        let response = serve(&state, &HeaderMap::new(), "/pair/12345678").await;
        assert_eq!(body(response).await, b"<html>disk</html>".as_slice());
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    // 房间缓存：凭据路径命中页面并下发 Cookie。
    #[tokio::test]
    async fn connect_path_serves_cached_page_and_sets_cookie() {
        let (state, token) = room_with_cache();
        let path = format!("/connect/{token}");
        let response = serve(&state, &HeaderMap::new(), &path).await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .expect("cookie set");
        assert!(cookie.starts_with("rh_room="), "{cookie}");
        assert!(cookie.contains("HttpOnly"), "{cookie}");
        assert_eq!(body(response).await, b"<html>cached</html>".as_slice());
    }

    // 房间缓存：配对码路径也能定位（只读，不消费配对码）。
    #[tokio::test]
    async fn pair_code_path_serves_cached_page() {
        let state = state_with(None);
        let (tx, _rx) = tokio::sync::mpsc::channel(64);
        let pair_code = match state
            .hub
            .bind_device(crate::hub::Peer::new(tx), None)
            .expect("device binds")
        {
            crate::hub::BindOutcome::DeviceWaitingPair { pair_code, .. } => pair_code,
            other => panic!("unexpected outcome {other:?}"),
        };
        let token = state.hub.token_for_pair(&pair_code).expect("pending pair");
        let data =
            crate::dist::build_archive(&[("index.html", "<html>via-pair</html>".as_bytes())], &[]);
        state
            .hub
            .store_dist(&token, "0.5.0", "hash-pair", &data)
            .expect("push dist");
        let response = serve(&state, &HeaderMap::new(), &format!("/pair/{pair_code}")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await, b"<html>via-pair</html>".as_slice());
    }

    // 房间缓存：Cookie 定位 hash 资源；缺失的带扩展名资源 404 不回退。
    #[tokio::test]
    async fn cookie_locates_cached_assets() {
        let (state, token) = room_with_cache();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("{ROOM_COOKIE}={token}").parse().unwrap(),
        );
        let response = serve(&state, &headers, "/assets/app.js").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );
        assert_eq!(body(response).await, b"console.log(1)".as_slice());

        let missing = serve(&state, &headers, "/assets/gone.js").await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    // 房间缓存：SPA 路由在缓存内回 index.html。
    #[tokio::test]
    async fn cache_spa_route_falls_back_to_index() {
        let (state, token) = room_with_cache();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("{ROOM_COOKIE}={token}").parse().unwrap(),
        );
        let response = serve(&state, &headers, "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await, b"<html>cached</html>".as_slice());
    }

    // 无效 Cookie 与空房间缓存回落内嵌/提示链。
    #[cfg(not(feature = "embed-dist"))]
    #[tokio::test]
    async fn stale_cookie_falls_back_to_hint() {
        let (state, _token) = room_with_cache();
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, "rh_room=stale-token".parse().unwrap());
        let response = serve(&state, &headers, "/connect/stale-token").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
