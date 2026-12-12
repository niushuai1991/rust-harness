//! embed-dist 特性下确保可嵌入目录存在：仓库根 dist 缺失时生成占位首页，
//! 保证 `--all-features` 构建与测试在不跑前端构建的机器上也能编译。
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_FEATURE_EMBED_DIST").is_err() {
        return;
    }
    println!("cargo:rerun-if-changed=../../dist");
    let dist = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("..")
        .join("..")
        .join("dist");
    if dist.join("index.html").exists() {
        return;
    }
    let _ = std::fs::create_dir_all(&dist);
    let _ = std::fs::write(
        dist.join("index.html"),
        "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><body><h1>Rust Harness 中转服务</h1>\
         <p>该二进制未包含前端构建产物：请先在仓库执行 <code>npm run build</code>，\
         再以 <code>--features embed-dist</code> 重新构建本服务。</p></body></html>",
    );
}
