//! 用 syntect 把源码切成带颜色的片段，供 cpui canvas 逐段绘制。

use cpui::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};

use crate::ast::Lang;

/// 一个着色片段：字节范围（相对于整篇文本）+ 颜色。
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub color: Color,
}

/// 高亮器，持有语法集与主题（构造一次，长期复用）。
pub struct Highlighter {
    syntax_set: SyntaxSet,
    theme: Theme,
}

impl Highlighter {
    pub fn new() -> Self {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let themes = ThemeSet::load_defaults();
        let theme = themes.themes["base16-ocean.dark"].clone();
        Highlighter { syntax_set, theme }
    }

    fn syntax(&self, lang: Lang) -> &SyntaxReference {
        self.syntax_set
            .find_syntax_by_name(lang.syntax_name())
            .or_else(|| self.syntax_set.find_syntax_by_extension(lang_ext(lang)))
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text())
    }

    /// 把整篇文本按行着色。换行符本身不着色（绘制时单独处理）。
    pub fn highlight(&self, text: &str, lang: Lang) -> Vec<Span> {
        let syntax = self.syntax(lang);
        let mut h = HighlightLines::new(syntax, &self.theme);
        let mut spans = Vec::new();
        let mut base = 0usize;

        // 逐行处理，保留行尾 \n 以维持 syntect 状态机正确。
        for line in text.split_inclusive('\n') {
            let colored = h.highlight_line(line, &self.syntax_set).unwrap_or_default();
            let mut line_cursor = 0usize;
            for (style, piece) in colored {
                let len = piece.len();
                if len == 0 {
                    continue;
                }
                // 去掉片段里的换行，单独处理。
                let piece_end = line_cursor + len;
                let visible_end = piece_end.min(line.trim_end_matches('\n').len());
                if line_cursor < visible_end {
                    spans.push(Span {
                        start: base + line_cursor,
                        end: base + visible_end,
                        color: to_color(style.foreground),
                    });
                }
                line_cursor = piece_end;
            }
            base += line.len();
        }
        spans
    }
}

fn lang_ext(lang: Lang) -> &'static str {
    match lang {
        Lang::Rust => "rs",
        Lang::JavaScript => "js",
        Lang::TypeScript => "ts",
        Lang::Python => "py",
    }
}

fn to_color(c: syntect::highlighting::Color) -> Color {
    Color {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: 1.0,
    }
}
