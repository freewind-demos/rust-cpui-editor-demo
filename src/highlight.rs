//! 基于 `tree-sitter-highlight`（支持 Markdown 语法注入与 TSX）与 `syntect` 兜底的多语言语法着色器，
//! 自动适配浅色与深色系统主题（IntelliJ Light / Darcula 配色语义）。

use std::collections::HashMap;

use cpui::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use tree_sitter::Language;
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter as TsHighlighter};

use crate::ast::Lang;

/// 单个语法高亮片段：字节范围（相对于整篇文本）+ 前景色。
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub color: Color,
}

/// 统一识别的 Tree-sitter capture 名称表（覆盖官方代码及 Markdown/JSX 查询）。
const RECOGNIZED_HIGHLIGHTS: &[&str] = &[
    "attribute",
    "boolean",
    "comment",
    "constant",
    "constant.builtin",
    "constructor",
    "embedded",
    "escape",
    "function",
    "function.builtin",
    "keyword",
    "markup.bold",
    "markup.heading",
    "markup.italic",
    "markup.link",
    "markup.link.url",
    "markup.list",
    "markup.quote",
    "markup.raw",
    "markup.strikethrough",
    "number",
    "operator",
    "property",
    "punctuation",
    "punctuation.bracket",
    "punctuation.delimiter",
    "punctuation.special",
    "string",
    "string.escape",
    "string.special",
    "tag",
    "text.emphasis",
    "text.literal",
    "text.reference",
    "text.strike",
    "text.strong",
    "text.title",
    "text.uri",
    "type",
    "type.builtin",
    "variable.builtin",
    "variable.member",
    "variable.parameter",
];

/// 语法高亮器：持有各语言 Tree-sitter HighlightConfiguration 与 Syntect 兜底，构造一次长期复用。
pub struct Highlighter {
    configs: HashMap<&'static str, HighlightConfiguration>,
    syntax_set: SyntaxSet,
    dark_theme: Theme,
    light_theme: Theme,
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl Highlighter {
    /// 初始化全部受支持语言的 Tree-sitter 高亮配置与 Syntect 兜底引擎。
    pub fn new() -> Self {
        let mut configs = HashMap::new();

        register_config(
            &mut configs,
            "rust",
            Language::new(tree_sitter_rust::LANGUAGE),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
            tree_sitter_rust::INJECTIONS_QUERY,
            "",
        );

        let ts_highlights = format!(
            "{}\n{}\n{}",
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            tree_sitter_typescript::HIGHLIGHTS_QUERY
        );
        let ts_locals = format!(
            "{}\n{}",
            tree_sitter_javascript::LOCALS_QUERY,
            tree_sitter_typescript::LOCALS_QUERY
        );
        register_config(
            &mut configs,
            "typescript",
            Language::new(tree_sitter_typescript::LANGUAGE_TSX),
            &ts_highlights,
            tree_sitter_javascript::INJECTIONS_QUERY,
            &ts_locals,
        );

        let js_highlights = format!(
            "{}\n{}",
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY
        );
        register_config(
            &mut configs,
            "javascript",
            Language::new(tree_sitter_javascript::LANGUAGE),
            &js_highlights,
            tree_sitter_javascript::INJECTIONS_QUERY,
            tree_sitter_javascript::LOCALS_QUERY,
        );

        register_config(
            &mut configs,
            "python",
            Language::new(tree_sitter_python::LANGUAGE),
            tree_sitter_python::HIGHLIGHTS_QUERY,
            "",
            "",
        );

        register_config(
            &mut configs,
            "go",
            Language::new(tree_sitter_go::LANGUAGE),
            tree_sitter_go::HIGHLIGHTS_QUERY,
            "",
            "",
        );

        register_config(
            &mut configs,
            "markdown",
            Language::new(tree_sitter_md::LANGUAGE),
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
            tree_sitter_md::INJECTION_QUERY_BLOCK,
            "",
        );

        register_config(
            &mut configs,
            "markdown_inline",
            Language::new(tree_sitter_md::INLINE_LANGUAGE),
            tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
            tree_sitter_md::INJECTION_QUERY_INLINE,
            "",
        );

        register_config(
            &mut configs,
            "bash",
            Language::new(tree_sitter_bash::LANGUAGE),
            tree_sitter_bash::HIGHLIGHT_QUERY,
            "",
            "",
        );

        let syntax_set = SyntaxSet::load_defaults_newlines();
        let themes = ThemeSet::load_defaults();
        let dark_theme = themes.themes["base16-ocean.dark"].clone();
        let light_theme = themes
            .themes
            .get("InspiredGitHub")
            .or_else(|| themes.themes.get("base16-ocean.light"))
            .cloned()
            .unwrap_or_else(|| dark_theme.clone());

        Highlighter {
            configs,
            syntax_set,
            dark_theme,
            light_theme,
        }
    }

    /// 按当前系统主题（深色/浅色）生成高亮颜色切片；纯文本直接返回空列表。
    pub fn highlight(&self, text: &str, lang: Lang, is_dark: bool) -> Vec<Span> {
        if lang == Lang::PlainText || text.is_empty() {
            return Vec::new();
        }

        if let Some(config) = self.config_for_lang(lang) {
            let mut ts_hl = TsHighlighter::new();
            let iter = ts_hl.highlight(config, text.as_bytes(), None, None, |lang_name| {
                self.resolve_injection(lang_name)
            });
            if let Ok(events) = iter {
                let mut spans = Vec::new();
                let mut stack: Vec<usize> = Vec::new();
                for ev in events.flatten() {
                    match ev {
                        HighlightEvent::HighlightStart(h) => stack.push(h.0),
                        HighlightEvent::HighlightEnd => {
                            stack.pop();
                        }
                        HighlightEvent::Source { start, end } => {
                            if start < end
                                && let Some(&idx) = stack.last()
                                && let Some(color) = color_for_highlight(idx, is_dark)
                            {
                                spans.push(Span { start, end, color });
                            }
                        }
                    }
                }
                return spans;
            }
        }

        // 兜底使用 syntect 逐行高亮。
        self.highlight_with_syntect(text, lang, is_dark)
    }

    fn config_for_lang(&self, lang: Lang) -> Option<&HighlightConfiguration> {
        let key = match lang {
            Lang::Rust => "rust",
            Lang::TypeScript => "typescript",
            Lang::JavaScript => "javascript",
            Lang::Python => "python",
            Lang::Go => "go",
            Lang::Markdown => "markdown",
            Lang::PlainText => return None,
        };
        self.configs.get(key)
    }

    fn resolve_injection(&self, name: &str) -> Option<&HighlightConfiguration> {
        let key = match name.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => "rust",
            "ts" | "tsx" | "typescript" => "typescript",
            "js" | "jsx" | "javascript" => "javascript",
            "py" | "python" => "python",
            "go" | "golang" => "go",
            "markdown_inline" => "markdown_inline",
            "markdown" | "md" => "markdown",
            "bash" | "sh" | "zsh" | "shell" => "bash",
            _ => return None,
        };
        self.configs.get(key)
    }

    fn syntax_syntect(&self, lang: Lang) -> &SyntaxReference {
        let ext = match lang {
            Lang::Rust => "rs",
            Lang::TypeScript => "ts",
            Lang::JavaScript => "js",
            Lang::Python => "py",
            Lang::Go => "go",
            Lang::Markdown => "md",
            Lang::PlainText => "txt",
        };
        self.syntax_set
            .find_syntax_by_extension(ext)
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text())
    }

    fn highlight_with_syntect(&self, text: &str, lang: Lang, is_dark: bool) -> Vec<Span> {
        let syntax = self.syntax_syntect(lang);
        let theme = if is_dark {
            &self.dark_theme
        } else {
            &self.light_theme
        };
        let mut h = HighlightLines::new(syntax, theme);
        let mut spans = Vec::new();
        let mut base = 0usize;

        for line in text.split_inclusive('\n') {
            let colored = h.highlight_line(line, &self.syntax_set).unwrap_or_default();
            let mut line_cursor = 0usize;
            for (style, piece) in colored {
                let len = piece.len();
                if len == 0 {
                    continue;
                }
                let piece_end = line_cursor + len;
                let visible_end = piece_end.min(line.trim_end_matches(['\n', '\r']).len());
                if line_cursor < visible_end {
                    spans.push(Span {
                        start: base + line_cursor,
                        end: base + visible_end,
                        color: Color {
                            r: style.foreground.r as f32 / 255.0,
                            g: style.foreground.g as f32 / 255.0,
                            b: style.foreground.b as f32 / 255.0,
                            a: 1.0,
                        },
                    });
                }
                line_cursor = piece_end;
            }
            base += line.len();
        }
        spans
    }
}

fn register_config(
    map: &mut HashMap<&'static str, HighlightConfiguration>,
    key: &'static str,
    language: Language,
    highlights: &str,
    injections: &str,
    locals: &str,
) {
    if let Ok(mut cfg) = HighlightConfiguration::new(language, key, highlights, injections, locals) {
        cfg.configure(RECOGNIZED_HIGHLIGHTS);
        map.insert(key, cfg);
    }
}

/// 将标准 capture 索引映射为 IntelliJ Darcula（暗色）/ IntelliJ Light（亮色）配色。
fn color_for_highlight(idx: usize, is_dark: bool) -> Option<Color> {
    let name = *RECOGNIZED_HIGHLIGHTS.get(idx)?;
    let hex = match name {
        "comment" | "text.strike" | "markup.strikethrough" => {
            if is_dark { 0x7f8c8d } else { 0x8c8c8c }
        }
        "string" | "string.special" | "text.literal" | "text.uri" | "markup.raw"
        | "markup.link.url" => {
            if is_dark { 0x6aab73 } else { 0x067d17 }
        }
        "string.escape" | "escape" => {
            if is_dark { 0xcf8e6d } else { 0x0037a6 }
        }
        "keyword" | "text.strong" | "markup.bold" | "markup.quote" => {
            if is_dark { 0xcf8e6d } else { 0x0033b3 }
        }
        "type" | "type.builtin" | "constructor" | "text.emphasis" | "markup.italic" => {
            if is_dark { 0x2aacb8 } else { 0x00627a }
        }
        "function" | "function.builtin" | "text.title" | "text.reference" | "markup.heading"
        | "markup.link" => {
            if is_dark { 0x56a8f5 } else { 0x00627a }
        }
        "number" | "boolean" | "constant" | "constant.builtin" => {
            if is_dark { 0x2aacb8 } else { 0x1750eb }
        }
        "property" | "variable.member" | "variable.parameter" | "variable.builtin" | "tag" => {
            if is_dark { 0xc77dbb } else { 0x871094 }
        }
        "attribute" => {
            if is_dark { 0xb3ae60 } else { 0x9e880d }
        }
        "operator" | "punctuation.special" | "markup.list" => {
            if is_dark { 0x93a1a1 } else { 0x59636e }
        }
        "punctuation" | "punctuation.bracket" | "punctuation.delimiter" => {
            if is_dark { 0xa9b7c6 } else { 0x3b4045 }
        }
        "embedded" => return None,
        _ => return None,
    };
    Some(Color::hex(hex))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn highlights_all_supported_languages_and_leaves_plain_text_empty() {
        let hl = Highlighter::new();
        for &lang in &[
            Lang::Rust,
            Lang::TypeScript,
            Lang::JavaScript,
            Lang::Python,
            Lang::Go,
            Lang::Markdown,
        ] {
            let src = sample::sample_for(lang);
            let spans = hl.highlight(src, lang, true);
            assert!(!spans.is_empty(), "{} 应生成语法高亮片段", lang.label());
            // 校验切片有序、不越界且不重叠。
            let mut prev_end = 0;
            for s in &spans {
                assert!(s.start < s.end && s.end <= src.len());
                assert!(s.start >= prev_end);
                prev_end = s.end;
            }
        }
        assert!(
            hl.highlight(sample::sample_for(Lang::PlainText), Lang::PlainText, false)
                .is_empty()
        );
    }
}
