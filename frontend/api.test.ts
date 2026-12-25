// 桌面模式判定：Tauri 注入只代表运行在桌面进程内的 WebView；「网页」面板
// 加载的外部页面（如手机连接地址）同样带注入但不被 ACL capability 覆盖，
// invoke 会被拒绝——必须按宿主 origin 区分，否则手机页面在面板里打开时
// 命令全部失败、界面只停在发送后的本地状态。
import { expect, it } from "vitest";
import { desktopAt, isHostFrontendOrigin } from "./api";

it("宿主 origin 只认打包宿主 tauri.localhost 与开发宿主 127.0.0.1:1420", () => {
  expect(isHostFrontendOrigin("tauri.localhost", "")).toBe(true);
  expect(isHostFrontendOrigin("tauri.localhost", "443")).toBe(true);
  expect(isHostFrontendOrigin("127.0.0.1", "1420")).toBe(true);
  // 中转服务与手机页面：即使被面板 WebView 加载也不是宿主前端。
  expect(isHostFrontendOrigin("127.0.0.1", "18787")).toBe(false);
  expect(isHostFrontendOrigin("relay.example.com", "443")).toBe(false);
  expect(isHostFrontendOrigin("60.205.247.227", "8787")).toBe(false);
  // devUrl 固定为 127.0.0.1:1420，localhost 别名不算宿主。
  expect(isHostFrontendOrigin("localhost", "1420")).toBe(false);
});

it("desktopAt(): 无 Tauri 注入时任何 origin 都是浏览器模式", () => {
  expect(desktopAt("tauri.localhost", "", false)).toBe(false);
  expect(desktopAt("127.0.0.1", "1420", false)).toBe(false);
});

it("desktopAt(): 有注入且页面在宿主 origin 时为桌面模式", () => {
  expect(desktopAt("tauri.localhost", "", true)).toBe(true);
  expect(desktopAt("127.0.0.1", "1420", true)).toBe(true);
});

it("desktopAt(): 有注入但页面是面板里打开的中转地址时为浏览器模式", () => {
  expect(desktopAt("127.0.0.1", "18787", true)).toBe(false);
  expect(desktopAt("relay.example.com", "443", true)).toBe(false);
});
