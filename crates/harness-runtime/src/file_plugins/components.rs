//! 组件发现：插件技能根目录与斜杠命令（`commands/*.md` + 清单路径声明）。

use super::manifest::{PluginManifest, is_kebab_case};
use std::path::{Path, PathBuf};

pub const ARGUMENTS_TOKEN: &str = "$ARGUMENTS";

/// 清单声明的组件路径解析与穿越校验：拒绝绝对路径、空路径和含 `..` 等非普通
/// 组件的路径；解析后（含符号链接）必须落在版本目录内且不是版本目录本身。
/// 版本缓存由安装复制产生（`fs::copy` 解引用符号链接），此处校验是纵深防御。
/// 不合法或目标不存在返回 `None`，调用方跳过该声明。
fn resolve_declared_path(version_dir: &Path, declared: &str) -> Option<PathBuf> {
    if declared.trim().is_empty() {
        return None;
    }
    let relative = Path::new(declared);
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let joined = version_dir.join(relative);
    if !joined.exists() {
        return None;
    }
    let base = version_dir.canonicalize().ok()?;
    let resolved = joined.canonicalize().ok()?;
    if resolved == base || !resolved.starts_with(&base) {
        return None;
    }
    Some(joined)
}

/// 插件斜杠命令。
#[derive(Debug, Clone, PartialEq)]
pub struct PluginCommand {
    pub plugin: String,
    pub name: String,
    /// `插件名:命令名`。
    pub full_name: String,
    pub description: Option<String>,
    /// 剥离 frontmatter 后的正文（提示词模板）。
    pub content: String,
}

/// 插件版本目录里的技能根目录：约定 `skills/` + 清单 `skills` 路径，目录存在才收录。
pub fn skill_roots(version_dir: &Path, manifest: &PluginManifest) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let default = version_dir.join("skills");
    if default.is_dir() {
        roots.push(default);
    }
    if let Some(extra) = &manifest.skills {
        for p in extra.to_vec() {
            let Some(dir) = resolve_declared_path(version_dir, &p) else {
                continue;
            };
            if dir.is_dir() && !roots.contains(&dir) {
                roots.push(dir);
            }
        }
    }
    roots
}

/// 发现插件命令：`commands/*.md`（顶层）+ 清单 `commands` 路径（文件或目录）。
/// frontmatter `name` 缺省取文件名 stem；非法 kebab-case 名跳过。
pub fn discover_commands(
    version_dir: &Path,
    manifest: &PluginManifest,
    plugin: &str,
) -> Vec<PluginCommand> {
    let mut files: Vec<PathBuf> = Vec::new();
    let default_dir = version_dir.join("commands");
    collect_md_files(&default_dir, &mut files);
    if let Some(extra) = &manifest.commands {
        for p in extra.to_vec() {
            let Some(f) = resolve_declared_path(version_dir, &p) else {
                continue;
            };
            if f.is_dir() {
                collect_md_files(&f, &mut files);
            } else if f.extension().and_then(|x| x.to_str()) == Some("md") && !files.contains(&f) {
                files.push(f);
            }
        }
    }
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let fm = crate::skills::parse_frontmatter(&text);
        let name = fm.name.clone().unwrap_or_else(|| {
            file.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        });
        if !is_kebab_case(&name) {
            continue;
        }
        out.push(PluginCommand {
            plugin: plugin.to_string(),
            full_name: format!("{plugin}:{name}"),
            name,
            description: fm.description,
            content: crate::skills::strip_frontmatter(&text).trim().to_string(),
        });
    }
    out
}

fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if !dir.is_dir() {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("md") && !out.contains(&p) {
                out.push(p);
            }
        }
    }
}

/// 模板展开：`$ARGUMENTS` 替换为参数；无占位符且参数非空时附加到末尾。
pub fn expand_command(content: &str, args: &str) -> String {
    let args = args.trim();
    if content.contains(ARGUMENTS_TOKEN) {
        content.replace(ARGUMENTS_TOKEN, args)
    } else if args.is_empty() {
        content.to_string()
    } else {
        format!("{content}\n\n{args}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn manifest_with(skills: Option<&str>, commands: Option<&str>) -> PluginManifest {
        let mut text = String::from("{\"name\":\"demo\"");
        if let Some(s) = skills {
            text.push_str(&format!(r#", "skills": {s}"#));
        }
        if let Some(c) = commands {
            text.push_str(&format!(r#", "commands": {c}"#));
        }
        text.push('}');
        PluginManifest::parse(&text).unwrap()
    }

    #[test]
    fn skill_roots_default_manifest_extra_and_dedup() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("skills").join("a")).unwrap();
        std::fs::create_dir_all(tmp.path().join("more-skills")).unwrap();
        let m = manifest_with(Some(r#"["skills", "more-skills", "missing"]"#), None);
        let roots = skill_roots(tmp.path(), &m);
        assert_eq!(
            roots,
            vec![
                PathBuf::from(tmp.path()).join("skills"),
                PathBuf::from(tmp.path()).join("more-skills")
            ]
        );
        let m2 = manifest_with(None, None);
        assert_eq!(
            skill_roots(tmp.path(), &m2),
            vec![tmp.path().join("skills")]
        );
    }

    #[test]
    fn discover_commands_from_dir_and_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let cmd_dir = tmp.path().join("commands");
        std::fs::create_dir_all(&cmd_dir).unwrap();
        std::fs::write(
            cmd_dir.join("alpha.md"),
            "---\nname: alpha\ndescription: 演示命令\n---\n模板正文 $ARGUMENTS",
        )
        .unwrap();
        std::fs::write(cmd_dir.join("beta.md"), "无 frontmatter 正文").unwrap();
        std::fs::write(cmd_dir.join("notes.txt"), "非 md 忽略").unwrap();
        let extra = tmp.path().join("extra-cmds");
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join("gamma.md"), "---\ndescription: 额外\n---\n内容").unwrap();
        let m = manifest_with(None, Some(r#""extra-cmds""#));
        let cmds = discover_commands(tmp.path(), &m, "demo");
        let names: Vec<&str> = cmds.iter().map(|c| c.full_name.as_str()).collect();
        assert_eq!(names, vec!["demo:alpha", "demo:beta", "demo:gamma"]);
        let alpha = &cmds[0];
        assert_eq!(alpha.description.as_deref(), Some("演示命令"));
        assert_eq!(alpha.content, "模板正文 $ARGUMENTS");
        assert_eq!(cmds[1].name, "beta", "frontmatter 缺省取文件 stem");
        assert_eq!(cmds[1].description, None);
        assert_eq!(cmds[2].content, "内容");
    }

    #[test]
    fn discover_commands_skips_invalid_names() {
        let tmp = tempfile::tempdir().unwrap();
        let cmd_dir = tmp.path().join("commands");
        std::fs::create_dir_all(&cmd_dir).unwrap();
        std::fs::write(cmd_dir.join("Bad Name.md"), "x").unwrap();
        let m = manifest_with(None, None);
        assert!(discover_commands(tmp.path(), &m, "demo").is_empty());
    }

    #[test]
    fn manifest_declared_paths_reject_traversal_and_absolutes() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(outside.path().join("skills")).unwrap();
        std::fs::write(outside.path().join("skills").join("SKILL.md"), "外部").unwrap();
        std::fs::create_dir_all(tmp.path().join("ok-skills")).unwrap();
        // 空路径、绝对路径、`..` 组件均拒绝
        let m = manifest_with(
            Some(r#"[ "", "C:/evil/skills", "../outside/skills", "ok-skills" ]"#),
            None,
        );
        let roots = skill_roots(tmp.path(), &m);
        assert_eq!(roots, vec![tmp.path().join("ok-skills")]);
        // 符号链接逃逸拒绝（无权限创建符号链接的环境跳过该断言）
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(
            outside.path().join("skills"),
            tmp.path().join("link-skills"),
        )
        .is_ok()
        {
            let m = manifest_with(Some(r#"["link-skills"]"#), None);
            assert!(skill_roots(tmp.path(), &m).is_empty());
        }
        #[cfg(not(windows))]
        if std::os::unix::fs::symlink(
            outside.path().join("skills"),
            tmp.path().join("link-skills"),
        )
        .is_ok()
        {
            let m = manifest_with(Some(r#"["link-skills"]"#), None);
            assert!(skill_roots(tmp.path(), &m).is_empty());
        }
    }

    #[test]
    fn expand_replaces_appends_and_noop() {
        assert_eq!(
            expand_command("使用 $ARGUMENTS 做事", "写测试"),
            "使用 写测试 做事"
        );
        assert_eq!(expand_command("无占位符", "补充"), "无占位符\n\n补充");
        assert_eq!(expand_command("无占位符", "  "), "无占位符");
        assert_eq!(expand_command("无参不附加", ""), "无参不附加");
    }
}
