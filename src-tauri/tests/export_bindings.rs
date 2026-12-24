// 生成 bindings 要 specta 递归展开整个命令类型图，曾在本机栈溢出；换用更大线程
// 栈（最高 1GB）仍溢出并伴随数十 GB 内存膨胀，属 specta 类型图展开的独立问题。
// 前端以手写 types.ts 为权威镜像，生成的 bindings.ts 不入 git，忽略本测试，
// 待类型图展开问题排查后再恢复。
//
// specta-typescript 由 `bindings` 特性门控（常规构建与 release 不编译它），
// 本文件随之仅在该特性下编译：cargo test --features bindings -- --ignored
#![cfg(feature = "bindings")]
#[test]
#[ignore = "specta 类型图展开在本机溢栈且内存膨胀，待单独排查（见上方说明）"]
fn export_frontend_bindings() {
    std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(|| rust_harness_desktop::export_bindings().unwrap())
        .unwrap()
        .join()
        .unwrap();
}
