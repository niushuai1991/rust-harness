//! 前端页面托管：显式 `--web-root` 磁盘目录优先，其次编译期内嵌构建产物
//! （`embed-dist` 特性），都没有时返回内建提示页。SPA 路由回退 index.html。
use std::path::Path;

use axum::extract::Request;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};

/// 编译期内嵌的前端构建产物（仓库根 `dist/`，构建顺序见 crate README）。
#[cfg(feature = "embed-dist")]
static EMBEDDED: include_dir::Dir = include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../dist");

pub async fn static_route(State(state): State<crate::AppState>, request: Request) -> Response {
    serve(state.web_root.as_deref(), request.uri().path()).await
}

/// 单次静态请求的完整回落链：磁盘目录 → 内嵌产物 → 提示页/404。
async fn serve(web_root: Option<&Path>, request_path: &str) -> Response {
    let relative = match normalize(request_path) {
        Some(relative) => relative,
        None => return not_found(),
    };
    if let Some(root) = web_root {
        if let Some(bytes) = read_disk(root, &relative).await {
            return bytes_response(&relative, bytes);
        }
        // 目录里连 index.html 都没有时回落内嵌与提示页；否则按 SPA 语义回退。
        let has_index = tokio::fs::metadata(root.join("index.html"))
            .await
            .map(|m| m.is_file())
            .unwrap_or(false);
        if !has_index {
            if let Some(response) = serve_embedded(&relative) {
                return response;
            }
            return missing_web_root(root).await;
        }
        if Path::new(&relative).extension().is_none()
            && let Some(bytes) = read_disk(root, "index.html").await
        {
            return bytes_response("index.html", bytes);
        }
        return not_found();
    }
    if let Some(response) = serve_embedded(&relative) {
        return response;
    }
    missing_embedded().await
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

/// 未提供 web-root 且没有内嵌产物时的提示页。
async fn missing_embedded() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(
            "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><body><h1>Rust Harness 中转服务</h1>\
             <p>服务正在运行，但没有可用的前端页面。</p>\
             <p>以 <code>--features embed-dist</code> 构建内嵌产物，或启动时以 <code>--web-root</code> 指向 dist 目录。</p></body></html>",
        ),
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
    use std::path::PathBuf;

    async fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("relay-web-{tag}-{}", std::process::id()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        root
    }

    #[tokio::test]
    async fn spa_routes_fall_back_to_index() {
        let root = temp_root("spa").await;
        tokio::fs::write(root.join("index.html"), "<html>ok</html>")
            .await
            .unwrap();
        let response = serve(Some(&root), "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"<html>ok</html>");
        let missing = serve(Some(&root), "/assets/nope.js").await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    // 显式目录为空：未启用内嵌时提示页；启用内嵌时回落内嵌首页。
    #[cfg(not(feature = "embed-dist"))]
    #[tokio::test]
    async fn empty_web_root_gets_builtin_hint() {
        let root = temp_root("empty").await;
        let response = serve(Some(&root), "/").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    #[cfg(feature = "embed-dist")]
    #[tokio::test]
    async fn empty_web_root_falls_back_to_embedded() {
        let root = temp_root("empty-embed").await;
        let response = serve(Some(&root), "/").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            &body[..],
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
        let response = serve(Some(&root), "/../secret.txt").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    // 未启用内嵌且未配置目录：提示页指引两种构建方式。
    #[cfg(not(feature = "embed-dist"))]
    #[tokio::test]
    async fn no_web_root_without_embed_gets_hint() {
        let response = serve(None, "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    // 启用内嵌后，即使 build.rs 只生成了占位首页，也能返回 200。
    #[cfg(feature = "embed-dist")]
    #[tokio::test]
    async fn embedded_index_serves_without_web_root() {
        let response = serve(None, "/pair/12345678").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(
            std::str::from_utf8(&body).unwrap().contains("Rust Harness"),
            "内嵌首页应可服务：{}",
            std::str::from_utf8(&body).unwrap()
        );
    }

    // 显式磁盘目录优先于内嵌产物。
    #[cfg(feature = "embed-dist")]
    #[tokio::test]
    async fn explicit_web_root_wins_over_embedded() {
        let root = temp_root("prefer").await;
        tokio::fs::write(root.join("index.html"), "<html>disk</html>")
            .await
            .unwrap();
        let response = serve(Some(&root), "/pair/12345678").await;
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"<html>disk</html>");
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }
}
