//! 文件插件系统：清单、登记、市场安装、版本化缓存与组件发现。
//!
//! 机制参考见 `docs/specs/plugin-system-reference.md`；一期覆盖清单解析、
//! 登记文件、安装与回收、启用状态合并、技能与斜杠命令注入。
pub mod manifest;
pub mod registry;
