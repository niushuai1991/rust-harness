//! 文件文本编辑核心：保留行尾的文本替换、UTF-8 BOM 处理与行尾归一化。
//!
//! 设计约定：模型提供的待替换文本按行内容参与匹配（与 CRLF/LF 行尾差异无关），
//! 替换结果遵循文件自身的行尾风格；未触及的行保持原行尾，避免混合行尾。

const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// 行尾风格。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// 文本编辑失败原因：未找到待替换文本；待替换文本出现多处。
#[derive(Debug, PartialEq, Eq)]
pub enum EditTextError {
    NotFound,
    Ambiguous,
}

#[derive(Clone)]
struct SourceLine {
    text: String,
    ending: Option<LineEnding>,
}

/// 把文本拆成逻辑行：每个完整行携带行内容与行尾风格，末行可能没有行尾。
/// 游标按 ASCII 行尾字节推进，切片边界始终落在 UTF-8 字符边界上。
fn parse_lines(text: &str) -> Vec<SourceLine> {
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut cursor = 0;
    while cursor < bytes.len() {
        let (ending, len) = match bytes[cursor] {
            b'\r' if bytes.get(cursor + 1) == Some(&b'\n') => (LineEnding::CrLf, 2),
            b'\r' => (LineEnding::Cr, 1),
            b'\n' => (LineEnding::Lf, 1),
            _ => {
                cursor += 1;
                continue;
            }
        };
        lines.push(SourceLine {
            text: text[start..cursor].to_owned(),
            ending: Some(ending),
        });
        cursor += len;
        start = cursor;
    }
    if start < bytes.len() {
        lines.push(SourceLine {
            text: text[start..].to_owned(),
            ending: None,
        });
    }
    lines
}

fn push_line(out: &mut String, line: &SourceLine) {
    out.push_str(&line.text);
    if let Some(ending) = line.ending {
        out.push_str(ending.as_str());
    }
}

fn join_lines(lines: &[SourceLine]) -> String {
    let mut out = String::with_capacity(
        lines
            .iter()
            .map(|l| l.text.len() + l.ending.map_or(0, |e| e.as_str().len()))
            .sum(),
    );
    for line in lines {
        push_line(&mut out, line);
    }
    out
}

/// 文本的首选行尾：第一个出现的行尾风格；无任何行尾时返回 None。
pub fn preferred_line_ending(text: &str) -> Option<LineEnding> {
    parse_lines(text).iter().find_map(|line| line.ending)
}

/// 把文本中所有行尾归一化为指定风格；末行原本没有行尾时保持没有。
pub fn normalize_line_endings(text: &str, ending: LineEnding) -> String {
    let mut lines = parse_lines(text);
    for line in &mut lines {
        if line.ending.is_some() {
            line.ending = Some(ending);
        }
    }
    join_lines(&lines)
}

/// 去掉文本开头的 UTF-8 BOM 字符。
pub fn strip_utf8_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// 字节序列是否以 UTF-8 BOM 开头。
pub fn has_utf8_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(&UTF8_BOM)
}

/// 按需在文本前补 UTF-8 BOM 后编码为字节。
pub fn encode_with_bom(text: &str, bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + if bom { UTF8_BOM.len() } else { 0 });
    if bom {
        out.extend_from_slice(&UTF8_BOM);
    }
    out.extend_from_slice(text.as_bytes());
    out
}

/// 在整行内容序列中寻找与 pattern 逐行相等的全部命中起点；
/// relaxed 为 true 时忽略各行尾随空白。
fn find_all_line_matches(texts: &[&str], pattern: &[&str], relaxed: bool) -> Vec<usize> {
    if pattern.is_empty() || pattern.len() > texts.len() {
        return Vec::new();
    }
    fn norm(s: &str, relaxed: bool) -> &str {
        if relaxed { s.trim_end() } else { s }
    }
    let mut hits = Vec::new();
    for i in 0..=texts.len() - pattern.len() {
        if (0..pattern.len()).all(|j| norm(texts[i + j], relaxed) == norm(pattern[j], relaxed)) {
            hits.push(i);
        }
    }
    hits
}

/// 在 content 中把 old 替换为 new，要求恰好命中一处。
///
/// 匹配依次降级：精确子串；整行内容相等（行尾差异不影响命中）；整行内容去除
/// 尾随空白后相等。每一级都要求恰好一处命中，否则按未找到/出现多处报错。
///
/// 替换结果的行尾规则：new 的行尾统一改写为文件首选行尾（无首选时保持 new
/// 自带行尾）；整行替换路径下，未触及行保留原行尾，new 末行未携带行尾时继承
/// 被替换段末行的原行尾（含文件末尾无行尾的情形）。
pub fn apply_text_edit(content: &str, old: &str, new: &str) -> Result<String, EditTextError> {
    let exact = content.matches(old).count();
    if exact > 1 {
        return Err(EditTextError::Ambiguous);
    }
    let preferred = preferred_line_ending(content);
    if exact == 1 {
        // new 的行尾统一为文件首选行尾，避免引入混合行尾。
        let normalized_new = match preferred {
            Some(ending) => normalize_line_endings(new, ending),
            None => new.to_owned(),
        };
        return Ok(content.replacen(old, &normalized_new, 1));
    }

    let content_lines = parse_lines(content);
    let old_lines = parse_lines(old);
    let new_lines = parse_lines(new);
    let old_texts: Vec<&str> = old_lines.iter().map(|l| l.text.as_str()).collect();
    if old_texts.is_empty() {
        return Err(EditTextError::NotFound);
    }
    let texts: Vec<&str> = content_lines.iter().map(|l| l.text.as_str()).collect();
    let mut hits = find_all_line_matches(&texts, &old_texts, false);
    if hits.is_empty() {
        hits = find_all_line_matches(&texts, &old_texts, true);
    }
    match hits.as_slice() {
        [] => Err(EditTextError::NotFound),
        [start] => {
            let start = *start;
            let old_len = old_texts.len();
            let tail_ending = content_lines[start + old_len - 1].ending;
            // new 以行尾结尾时其末行同样使用首选行尾，否则继承被替换段末行行尾。
            let new_ends_with_ending = new_lines.last().is_some_and(|l| l.ending.is_some());
            let mut out = String::new();
            for line in &content_lines[..start] {
                push_line(&mut out, line);
            }
            let count = new_lines.len();
            for (index, line) in new_lines.iter().enumerate() {
                let mut line = line.clone();
                line.ending = if index + 1 == count {
                    if new_ends_with_ending {
                        preferred.or(line.ending)
                    } else {
                        tail_ending
                    }
                } else {
                    preferred.or(line.ending)
                };
                push_line(&mut out, &line);
            }
            for line in &content_lines[start + old_len..] {
                push_line(&mut out, line);
            }
            Ok(out)
        }
        _ => Err(EditTextError::Ambiguous),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crlf_content_matches_lf_old_and_keeps_crlf() {
        let content = "line1\r\nline2\r\nline3\r\n";
        let updated =
            apply_text_edit(content, "line1\nline2\n", "FIRST\nSECOND\n").expect("应命中");
        assert_eq!(updated, "FIRST\r\nSECOND\r\nline3\r\n");
    }

    #[test]
    fn exact_substring_hit_normalizes_new_endings_to_preferred() {
        // old 恰好以原样字节命中（含 CRLF），但 new 用 LF：应归一化为文件首选行尾。
        let content = "line1\r\nline2\r\n";
        let updated = apply_text_edit(content, "line1\r\n", "FIRST\n").expect("应命中");
        assert_eq!(updated, "FIRST\r\nline2\r\n");
    }

    #[test]
    fn lf_content_normalizes_crlf_new() {
        let content = "a\nb\n";
        let updated = apply_text_edit(content, "a\n", "X\r\nY\r\n").expect("应命中");
        assert_eq!(updated, "X\nY\nb\n");
    }

    #[test]
    fn intraline_replacement_keeps_other_endings() {
        let content = "value = 1\r\nkeep = 2\r\n";
        let updated = apply_text_edit(content, "value = 1", "value = 42").expect("应命中");
        assert_eq!(updated, "value = 42\r\nkeep = 2\r\n");
    }

    #[test]
    fn eof_without_trailing_newline_inherits_none() {
        let content = "a\r\nlast";
        let updated = apply_text_edit(content, "last", "end").expect("应命中");
        assert_eq!(updated, "a\r\nend");
    }

    #[test]
    fn new_with_trailing_newline_uses_preferred_at_eof() {
        let content = "a\r\nlast";
        let updated = apply_text_edit(content, "last\n", "end\n").expect("应命中");
        assert_eq!(updated, "a\r\nend\r\n");
    }

    #[test]
    fn not_found_when_no_level_matches() {
        let err = apply_text_edit("a\r\nb\r\n", "missing\n", "x\n").unwrap_err();
        assert_eq!(err, EditTextError::NotFound);
    }

    #[test]
    fn ambiguous_when_multiple_matches() {
        let err = apply_text_edit("dup\r\ndup\r\n", "dup", "x").unwrap_err();
        assert_eq!(err, EditTextError::Ambiguous);
    }

    #[test]
    fn relaxed_match_ignores_trailing_whitespace() {
        let content = "return 0;   \r\nkeep\r\n";
        let updated = apply_text_edit(content, "return 0;\n", "return 1;\n").expect("应命中");
        assert_eq!(updated, "return 1;\r\nkeep\r\n");
    }

    #[test]
    fn delete_whole_line_with_empty_new() {
        let content = "a\r\nb\r\nc\r\n";
        let updated = apply_text_edit(content, "b\n", "").expect("应命中");
        assert_eq!(updated, "a\r\nc\r\n");
    }

    #[test]
    fn strip_and_detect_bom() {
        assert!(has_utf8_bom(&[0xEF, 0xBB, 0xBF, b'a']));
        assert!(!has_utf8_bom(b"abc"));
        assert_eq!(strip_utf8_bom("\u{feff}abc"), "abc");
        assert_eq!(strip_utf8_bom("abc"), "abc");
        assert_eq!(encode_with_bom("abc", true)[..3], [0xEF, 0xBB, 0xBF]);
        assert_eq!(encode_with_bom("abc", false), b"abc".to_vec());
    }

    #[test]
    fn preferred_line_ending_detects_first_style() {
        assert_eq!(preferred_line_ending("a\r\nb\r\n"), Some(LineEnding::CrLf));
        assert_eq!(preferred_line_ending("a\nb\n"), Some(LineEnding::Lf));
        assert_eq!(preferred_line_ending("a\rb\r\n"), Some(LineEnding::Cr));
        // 混合行尾取第一个出现的风格。
        assert_eq!(preferred_line_ending("a\nb\r\n"), Some(LineEnding::Lf));
        assert_eq!(preferred_line_ending("single line"), None);
        assert_eq!(preferred_line_ending(""), None);
    }

    #[test]
    fn normalize_line_endings_unifies_all_endings() {
        let mixed = "a\r\nb\nc\r";
        assert_eq!(
            normalize_line_endings(mixed, LineEnding::CrLf),
            "a\r\nb\r\nc\r\n"
        );
        assert_eq!(normalize_line_endings(mixed, LineEnding::Lf), "a\nb\nc\n");
        // 末行无行尾保持无行尾。
        assert_eq!(normalize_line_endings("a\nb", LineEnding::CrLf), "a\r\nb");
        assert_eq!(normalize_line_endings("", LineEnding::CrLf), "");
    }
}
