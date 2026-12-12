//! 前端构建产物的静态托管：SPA 回退与 MIME 推断，不引入额外静态文件依赖。
use std::path::{Path, PathBuf};

use axum::extract::Request;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};

#[derive(Clone)]
pub struct WebConfig {
    pub web_root: PathBuf,
}

pub async fn static_route(State(state): State<crate::AppState>, request: Request) -> Response {
    serve_path(&state.web_root, request.uri().path()).await
}

/// 按请求路径回退：带扩展名缺文件返回 404；无扩展名（SPA 路由）回 index.html。
async fn serve_path(web_root: &Path, request_path: &str) -> Response {
    let relative = request_path.trim_start_matches('/');
    let relative = if relative.is_empty() {
        "index.html"
    } else {
        relative
    };
    if relative.split('/').any(|segment| segment == "..") {
        return not_found();
    }
    let target = web_root.join(relative);
    let file = if tokio::fs::metadata(&target)
        .await
        .map(|m| m.is_file())
        .unwrap_or(false)
    {
        Some(target)
    } else if Path::new(relative).extension().is_none() {
        let index = web_root.join("index.html");
        tokio::fs::metadata(&index)
            .await
            .map(|m| m.is_file())
            .unwrap_or(false)
            .then_some(index)
    } else {
        None
    };
    match file {
        Some(path) => match tokio::fs::read(&path).await {
            Ok(bytes) => ([(header::CONTENT_TYPE, mime_for(&path))], bytes).into_response(),
            Err(_) => not_found(),
        },
        None => missing_web_root(web_root).await,
    }
}

/// index.html 缺失时的内建提示页：服务本身正常，指引配置构建产物目录。
async fn missing_web_root(web_root: &Path) -> Response {
    if tokio::fs::metadata(web_root.join("index.html"))
        .await
        .is_ok()
    {
        return not_found();
    }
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

    #[tokio::test]
    async fn spa_routes_fall_back_to_index() {
        let root = std::env::temp_dir().join(format!("relay-web-{}", std::process::id()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        tokio::fs::write(root.join("index.html"), "<html>ok</html>")
            .await
            .unwrap();
        let response = serve_path(&root, "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"<html>ok</html>");
        let missing = serve_path(&root, "/assets/nope.js").await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    #[tokio::test]
    async fn missing_web_root_gets_builtin_hint() {
        let root = std::env::temp_dir().join(format!("relay-empty-{}", std::process::id()));
        let response = serve_path(&root, "/").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn traversal_is_rejected() {
        let root = std::env::temp_dir().join(format!("relay-trav-{}", std::process::id()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let response = serve_path(&root, "/../secret.txt").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }
}
