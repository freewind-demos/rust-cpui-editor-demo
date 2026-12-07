//! 基于 tree-sitter 的多语言语法树引擎与能力模型：
//! 1. 支持 Rust / TypeScript(TSX) / JavaScript / Python / Go / Markdown 与纯文本模式；
//! 2. 提供语言能力裁剪描述（AST / 行注释 / 大纲 / 格式化）；
//! 3. 实时解析语法树，查询最小命名 AST 节点、提取结构化大纲 OutlineItem；
//! 4. 按 IDEA 习惯逐层扩选（单词 -> 定界符内部 -> AST 节点 / Markdown 章节 / 纯文本段落 -> 全文）；
//! 5. 收集注释与字符串范围，提供忽略非代码区间的括号跳转与保留注释的结构化格式化。

use std::ops::Range;

use tree_sitter::{Language, Node, Parser, Tree};

/// 编辑器可选语言能力（用于纯文本等受限模式下的命令裁剪）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageFeature {
    #[allow(dead_code)]
    Ast,
    Comment,
    Outline,
    Format,
}

/// 单个语言启用的能力集合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageCapabilities {
    pub ast: bool,
    pub comment: bool,
    pub outline: bool,
    pub format: bool,
}

impl LanguageCapabilities {
    /// 判断是否具备指定能力。
    pub fn supports(self, feature: LanguageFeature) -> bool {
        match feature {
            LanguageFeature::Ast => self.ast,
            LanguageFeature::Comment => self.comment,
            LanguageFeature::Outline => self.outline,
            LanguageFeature::Format => self.format,
        }
    }
}

/// 支持的编程语言及纯文本模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Go,
    Markdown,
    PlainText,
}

impl Lang {
    /// 界面展示的语言名称。
    pub fn label(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::TypeScript => "TypeScript",
            Lang::JavaScript => "JavaScript",
            Lang::Python => "Python",
            Lang::Go => "Go",
            Lang::Markdown => "Markdown",
            Lang::PlainText => "纯文本",
        }
    }

    /// 大纲浮层等界面展示的文件名。
    pub fn file_name(self) -> &'static str {
        match self {
            Lang::Rust => "task_formatter.rs",
            Lang::TypeScript => "taskFormatter.tsx",
            Lang::JavaScript => "taskFormatter.js",
            Lang::Python => "task_formatter.py",
            Lang::Go => "task_formatter.go",
            Lang::Markdown => "guide.md",
            Lang::PlainText => "notes.txt",
        }
    }

    /// 全部受支持语言/模式列表。
    pub fn all() -> &'static [Lang] {
        &[
            Lang::Rust,
            Lang::TypeScript,
            Lang::JavaScript,
            Lang::Python,
            Lang::Go,
            Lang::Markdown,
            Lang::PlainText,
        ]
    }

    /// 当前语言启用的能力集合。
    pub fn capabilities(self) -> LanguageCapabilities {
        match self {
            Lang::PlainText => LanguageCapabilities {
                ast: false,
                comment: false,
                outline: false,
                format: false,
            },
            Lang::Rust
            | Lang::TypeScript
            | Lang::JavaScript
            | Lang::Python
            | Lang::Go
            | Lang::Markdown => LanguageCapabilities {
                ast: true,
                comment: true,
                outline: true,
                format: true,
            },
        }
    }

    /// 行注释前缀；无注释能力时返回 `None`。
    pub fn comment_prefix(self) -> Option<&'static str> {
        match self {
            Lang::Rust | Lang::TypeScript | Lang::JavaScript | Lang::Go | Lang::Markdown => {
                Some("//")
            }
            Lang::Python => Some("#"),
            Lang::PlainText => None,
        }
    }

    /// 获取对应的 tree-sitter grammar（纯文本返回 `None`）。
    fn language(self) -> Option<Language> {
        match self {
            Lang::Rust => Some(Language::new(tree_sitter_rust::LANGUAGE)),
            Lang::TypeScript => Some(Language::new(tree_sitter_typescript::LANGUAGE_TSX)),
            Lang::JavaScript => Some(Language::new(tree_sitter_javascript::LANGUAGE)),
            Lang::Python => Some(Language::new(tree_sitter_python::LANGUAGE)),
            Lang::Go => Some(Language::new(tree_sitter_go::LANGUAGE)),
            Lang::Markdown => Some(Language::new(tree_sitter_md::LANGUAGE)),
            Lang::PlainText => None,
        }
    }

    /// 默认缩进单元（用于结构化格式化）。
    fn indent_unit(self) -> &'static str {
        match self {
            Lang::TypeScript | Lang::JavaScript => "  ",
            Lang::Go => "\t",
            Lang::Rust | Lang::Python | Lang::Markdown | Lang::PlainText => "    ",
        }
    }

    /// 是否使用 `{}` 花括号块驱动自动缩进格式化。
    fn uses_brace_formatting(self) -> bool {
        matches!(
            self,
            Lang::Rust | Lang::TypeScript | Lang::JavaScript | Lang::Go
        )
    }

    /// 允许保留的最大连续空行数。
    fn max_blank_lines(self) -> usize {
        match self {
            Lang::Python => 2,
            _ => 1,
        }
    }
}

/// 大纲符号类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineItemKind {
    Interface,
    Class,
    Struct,
    Enum,
    Trait,
    Function,
    Method,
    Property,
    Variable,
    Heading,
    Module,
}

impl OutlineItemKind {
    /// 单字符图标徽章。
    pub fn badge(self) -> &'static str {
        match self {
            OutlineItemKind::Interface => "I",
            OutlineItemKind::Class => "C",
            OutlineItemKind::Struct => "S",
            OutlineItemKind::Enum => "E",
            OutlineItemKind::Trait => "T",
            OutlineItemKind::Function => "F",
            OutlineItemKind::Method => "M",
            OutlineItemKind::Property => "P",
            OutlineItemKind::Variable => "V",
            OutlineItemKind::Heading => "H",
            OutlineItemKind::Module => "N",
        }
    }
}

/// 文件结构大纲单条符号条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub id: String,
    pub name: String,
    pub kind: OutlineItemKind,
    pub depth: usize,
    pub offset: usize,
    /// 1-based 行号。
    pub line: usize,
}

/// 括号匹配结果：左括号字节位置、右括号字节位置、本次跳转目标位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BracketMatch {
    pub open: usize,
    pub close: usize,
    pub target: usize,
}

/// Tree-sitter AST 引擎，缓存当前语言与最近一次解析出的语法树。
pub struct AstEngine {
    pub lang: Lang,
    tree: Option<Tree>,
    cached_non_code: Vec<Range<usize>>,
}

impl Default for AstEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AstEngine {
    /// 创建默认（Rust）AST 引擎。
    pub fn new() -> Self {
        AstEngine {
            lang: Lang::Rust,
            tree: None,
            cached_non_code: Vec::new(),
        }
    }

    /// 切换目标语言并清空旧树。
    pub fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        self.tree = None;
        self.cached_non_code.clear();
    }

    /// 解析整份文本并缓存最新 AST 与非代码区间。
    pub fn parse(&mut self, text: &str) {
        self.cached_non_code.clear();
        let Some(language) = self.lang.language() else {
            self.tree = None;
            return;
        };
        let mut parser = Parser::new();
        if parser.set_language(&language).is_err() {
            self.tree = None;
            return;
        }
        self.tree = parser.parse(text, None);
        if let Some(root) = self.tree.as_ref().map(|t| t.root_node()) {
            if self.lang == Lang::Markdown {
                collect_markdown_fenced_non_code(root, text, &mut self.cached_non_code);
            } else {
                collect_non_code_nodes(root, &mut self.cached_non_code);
            }
        }
    }

    /// 返回给定选区/光标处的最小命名 AST 节点类型名，用于在顶部栏实时展示上下文。
    pub fn current_node_type(&self, start: usize, end: usize) -> String {
        if !self.lang.capabilities().ast {
            return if start != end {
                String::from("selection")
            } else {
                String::from("plain_text")
            };
        }
        let Some(root) = self.tree.as_ref().map(|t| t.root_node()) else {
            return String::from("-");
        };
        let (s, e) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let mut cursor = root.descendant_for_byte_range(s, e);
        while let Some(node) = cursor {
            if node.is_named() {
                return node.kind().to_string();
            }
            cursor = node.parent();
        }
        root.kind().to_string()
    }

    /// 提取当前语法树的大纲条目（纯文本模式返回空列表）。
    pub fn outline_items(&self, text: &str) -> Vec<OutlineItem> {
        if !self.lang.capabilities().outline {
            return Vec::new();
        }
        let Some(root) = self.tree.as_ref().map(|t| t.root_node()) else {
            return Vec::new();
        };
        extract_outline(self.lang, root, text)
    }

    /// 按 IDEA 习惯计算下一层更大选区：
    /// - 代码语言：单词 -> 定界符内部 -> AST 祖先链 -> 括号对 -> 行 -> 全文；
    /// - Markdown：单词 -> 括号对 -> 行 -> 段落 -> 章节 -> 全文；
    /// - 纯文本：单词 -> 括号对 -> 行（去缩进/全行）-> 段落 -> 全文。
    pub fn expanded_range(&self, text: &str, current: Range<usize>) -> Range<usize> {
        let len = text.len();
        let cur_start = current.start.min(len);
        let cur_end = current.end.min(len).max(cur_start);
        let cur = cur_start..cur_end;

        let mut candidates: Vec<Range<usize>> = Vec::new();

        // 1. 若当前为折叠光标，先尝试收集所在单词作为第一层选区。
        if cur.is_empty()
            && let Some(word) = word_range_at(text, cur.start)
        {
            candidates.push(word);
        }

        let mut ast_and_bracket_candidates: Vec<Range<usize>> = Vec::new();

        // 2. 沿 Tree-sitter 祖先链向上收集全部语义节点及定界符内部区域（跳过单字符匿名标点叶节点）。
        if self.lang.capabilities().ast
            && let Some(root) = self.tree.as_ref().map(|t| t.root_node())
        {
            let mut seeds = Vec::new();
            if let Some(n) = root.descendant_for_byte_range(cur.start, cur.end) {
                seeds.push(n);
            }
            // 光标紧贴在单词/定界符右侧时，同时尝试向前退一个字符的节点，避免直接跳到整句。
            if cur.is_empty() && cur.start > 0 {
                let prev = prev_char_boundary(text, cur.start);
                if let Some(n) = root.descendant_for_byte_range(prev, cur.start) {
                    seeds.push(n);
                }
            }

            let bytes = text.as_bytes();
            for seed in seeds {
                let mut cursor = Some(seed);
                while let Some(node) = cursor {
                    let r = node.byte_range();
                    let rs = r.start.min(len);
                    let re = r.end.min(len);
                    if rs < re {
                        // 跳过单字符匿名标点叶节点（如孤立的 `{` `}` `(` `)` `[` `]` 等），
                        // 确保光标紧贴括号时优先选中 `{}` 内部或 `{ ... }` 块。
                        let is_single_anon_punct = !node.is_named()
                            && re - rs == 1
                            && matches!(
                                bytes[rs],
                                b'{' | b'}' | b'(' | b')' | b'[' | b']' | b'<' | b'>' | b';' | b',' | b'.' | b':'
                            );
                        if !is_single_anon_punct {
                            ast_and_bracket_candidates.push(rs..re);
                            // 对成对定界符包裹的结构，额外提供去掉首尾定界符的“内部内容”候选层。
                            if re - rs >= 2 {
                                let first = bytes[rs];
                                let last = bytes[re - 1];
                                let paired = matches!(
                                    (first, last),
                                    (b'{', b'}')
                                        | (b'(', b')')
                                        | (b'[', b']')
                                        | (b'<', b'>')
                                        | (b'"', b'"')
                                        | (b'\'', b'\'')
                                        | (b'`', b'`')
                                );
                                if paired && rs + 1 < re - 1 {
                                    ast_and_bracket_candidates.push((rs + 1)..(re - 1));
                                }
                            }
                        }
                    }
                    cursor = node.parent();
                }
            }
        }

        // 3. 通用括号对内外层（跳过注释与字符串）。
        let bracket_pairs = collect_bracket_pair_ranges(text, &self.cached_non_code);
        ast_and_bracket_candidates.extend(bracket_pairs.iter().cloned());

        candidates.extend(ast_and_bracket_candidates.iter().cloned());

        // 4. 当前行（去前导空白 + 全行）与自然段落：
        // 若与任意 AST 节点或括号对区间发生跨边界部分重叠，则必须过滤，
        // 避免跨行块的半截标题行（如 `export class OrderRenderer {`）或尾括号行抢占 `{}` 内部。
        let mut line_and_para_candidates = Vec::new();
        collect_line_and_paragraph_candidates(text, cur.start, &mut line_and_para_candidates);
        for lp in line_and_para_candidates {
            let trimmed_single_bracket = text
                .get(lp.clone())
                .map(|s| s.trim())
                .is_some_and(|t| matches!(t, "{" | "}" | "(" | ")" | "[" | "]"));
            if trimmed_single_bracket {
                continue;
            }
            let crosses_ast_or_bracket = ast_and_bracket_candidates.iter().any(|r| {
                let partial_after_start = r.start > lp.start && r.start < lp.end && r.end > lp.end;
                let partial_before_end = r.start < lp.start && r.end > lp.start && r.end <= lp.end;
                partial_after_start || partial_before_end
            }) || bracket_pairs.iter().any(|r| {
                (r.start >= lp.start && r.start < lp.end && r.end > lp.end)
                    || (r.start < lp.start && r.end > lp.start && r.end <= lp.end)
            });
            if !crosses_ast_or_bracket {
                candidates.push(lp);
            }
        }

        // 5. 兜底整篇文档。
        if len > 0 {
            candidates.push(0..len);
        }

        // 筛选出严格覆盖且范围大于当前选区的最小候选。
        let mut strictly_larger: Vec<Range<usize>> = candidates
            .into_iter()
            .filter(|c| c.start <= cur.start && c.end >= cur.end && *c != cur)
            .collect();
        strictly_larger.sort_by(|a, b| {
            let la = a.end - a.start;
            let lb = b.end - b.start;
            la.cmp(&lb).then_with(|| b.start.cmp(&a.start))
        });

        strictly_larger.into_iter().next().unwrap_or(cur)
    }

    /// 跳到光标前最近一个未被闭合的外层左括号 `(`, `[`, `{`（跳过注释与字符串）。
    pub fn enclosing_open_bracket(&self, text: &str, offset: usize) -> Option<usize> {
        let ignored = &self.cached_non_code;
        let bytes = text.as_bytes();
        let limit = offset.min(bytes.len());

        let mut depth_round = 0usize;
        let mut depth_square = 0usize;
        let mut depth_curly = 0usize;

        let mut i = limit;
        while i > 0 {
            i -= 1;
            if is_inside(i, ignored) {
                continue;
            }
            match bytes[i] {
                b')' => depth_round += 1,
                b'(' => {
                    if depth_round == 0 {
                        return Some(i);
                    }
                    depth_round -= 1;
                }
                b']' => depth_square += 1,
                b'[' => {
                    if depth_square == 0 {
                        return Some(i);
                    }
                    depth_square -= 1;
                }
                b'}' => depth_curly += 1,
                b'{' => {
                    if depth_curly == 0 {
                        return Some(i);
                    }
                    depth_curly -= 1;
                }
                _ => {}
            }
        }
        None
    }

    /// 检测光标当前位置或左侧一格是否有代码括号，若有则返回配对信息与跳转目标（跳过注释与字符串）。
    pub fn matching_bracket(&self, text: &str, offset: usize) -> Option<BracketMatch> {
        let bytes = text.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        let ignored = &self.cached_non_code;
        let clamped = offset.min(bytes.len());

        // 优先检查光标所在字符，再检查光标左侧紧邻字符。
        let mut positions = Vec::with_capacity(2);
        if clamped < bytes.len() {
            positions.push(clamped);
        }
        if clamped > 0 {
            positions.push(clamped - 1);
        }

        for pos in positions {
            if is_inside(pos, ignored) {
                continue;
            }
            match bytes[pos] {
                b'(' => {
                    if let Some(close) = find_matching_forward(bytes, pos, b'(', b')', ignored) {
                        return Some(BracketMatch {
                            open: pos,
                            close,
                            target: close,
                        });
                    }
                }
                b'[' => {
                    if let Some(close) = find_matching_forward(bytes, pos, b'[', b']', ignored) {
                        return Some(BracketMatch {
                            open: pos,
                            close,
                            target: close,
                        });
                    }
                }
                b'{' => {
                    if let Some(close) = find_matching_forward(bytes, pos, b'{', b'}', ignored) {
                        return Some(BracketMatch {
                            open: pos,
                            close,
                            target: close,
                        });
                    }
                }
                b')' => {
                    if let Some(open) = find_matching_backward(bytes, pos, b'(', b')', ignored) {
                        return Some(BracketMatch {
                            open,
                            close: pos,
                            target: open,
                        });
                    }
                }
                b']' => {
                    if let Some(open) = find_matching_backward(bytes, pos, b'[', b']', ignored) {
                        return Some(BracketMatch {
                            open,
                            close: pos,
                            target: open,
                        });
                    }
                }
                b'}' => {
                    if let Some(open) = find_matching_backward(bytes, pos, b'{', b'}', ignored) {
                        return Some(BracketMatch {
                            open,
                            close: pos,
                            target: open,
                        });
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// 格式化当前语言源码（保留全部注释与字符串，清理行尾空白、规范连续空行；对花括号语言按 AST 非代码感知重排缩进）。
    pub fn format_document(&self, text: &str) -> Option<String> {
        if !self.lang.capabilities().format {
            return None;
        }
        let formatted = if self.lang.uses_brace_formatting() {
            format_brace_language(
                text,
                &self.cached_non_code,
                self.lang.indent_unit(),
                self.lang.max_blank_lines(),
            )
        } else {
            trim_trailing_whitespace_and_blanks(text, self.lang.max_blank_lines())
        };
        Some(formatted)
    }
}

// ---------- Outline 提取（按语言基于 Tree-sitter CST） ----------

fn extract_outline(lang: Lang, root: Node<'_>, text: &str) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    let mut seq = 0usize;

    let mut push_item = |name_node: Option<Node<'_>>, kind: OutlineItemKind, depth: usize| {
        let Some(node) = name_node else {
            return;
        };
        let range = node.byte_range();
        let Some(raw) = text.get(range.clone()) else {
            return;
        };
        let name = raw.trim();
        if name.is_empty() {
            return;
        }
        seq += 1;
        items.push(OutlineItem {
            id: format!("{}-{seq}", lang.label()),
            name: name.to_string(),
            kind,
            depth,
            offset: range.start,
            line: node.start_position().row + 1,
        });
    };

    match lang {
        Lang::Rust => visit_rust_outline(root, 0, false, &mut push_item),
        Lang::TypeScript => visit_ts_outline(root, 0, &mut push_item),
        Lang::JavaScript => visit_js_outline(root, 0, &mut push_item),
        Lang::Python => visit_python_outline(root, false, false, &mut push_item),
        Lang::Go => visit_go_outline(root, &mut push_item),
        Lang::Markdown => visit_markdown_outline(root, text, &mut push_item),
        Lang::PlainText => {}
    }

    items
}

fn node_text<'a>(node: Node<'_>, text: &'a str) -> &'a str {
    text.get(node.byte_range()).unwrap_or("")
}

fn visit_rust_outline<'a, F>(
    node: Node<'a>,
    depth: usize,
    inside_container: bool,
    push: &mut F,
) where
    F: FnMut(Option<Node<'a>>, OutlineItemKind, usize),
{
    match node.kind() {
        "struct_item" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Struct, 0);
            if let Some(body) = node.child_by_field_name("body") {
                for i in 0..body.named_child_count() {
                    if let Some(child) = body.named_child(i as u32)
                        && child.kind() == "field_declaration"
                    {
                        push(child.child_by_field_name("name"), OutlineItemKind::Property, 1);
                    }
                }
            }
        }
        "enum_item" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Enum, 0);
        }
        "trait_item" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Trait, 0);
            if let Some(body) = node.child_by_field_name("body") {
                for i in 0..body.named_child_count() {
                    if let Some(child) = body.named_child(i as u32) {
                        visit_rust_outline(child, 1, true, push);
                    }
                }
            }
        }
        "type_item" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Interface, 0);
        }
        "impl_item" => {
            push(node.child_by_field_name("type"), OutlineItemKind::Class, 0);
            if let Some(body) = node.child_by_field_name("body") {
                for i in 0..body.named_child_count() {
                    if let Some(child) = body.named_child(i as u32) {
                        visit_rust_outline(child, 1, true, push);
                    }
                }
            }
        }
        "function_item" | "function_signature_item" => {
            let kind = if inside_container {
                OutlineItemKind::Method
            } else {
                OutlineItemKind::Function
            };
            push(node.child_by_field_name("name"), kind, depth);
        }
        "const_item" | "static_item" => {
            if !inside_container && node.parent().is_some_and(|p| p.kind() == "source_file") {
                push(node.child_by_field_name("name"), OutlineItemKind::Variable, 0);
            }
        }
        "mod_item" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Module, depth);
            if let Some(body) = node.child_by_field_name("body") {
                for i in 0..body.named_child_count() {
                    if let Some(child) = body.named_child(i as u32) {
                        visit_rust_outline(child, depth + 1, false, push);
                    }
                }
            }
        }
        _ => {
            for i in 0..node.named_child_count() {
                if let Some(child) = node.named_child(i as u32) {
                    visit_rust_outline(child, depth, inside_container, push);
                }
            }
        }
    }
}

fn visit_ts_outline<'a, F>(node: Node<'a>, member_depth: usize, push: &mut F)
where
    F: FnMut(Option<Node<'a>>, OutlineItemKind, usize),
{
    match node.kind() {
        "interface_declaration" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Interface, 0);
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_ts_outline(c, 1, push);
                }
            }
        }
        "type_alias_declaration" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Interface, 0);
        }
        "enum_declaration" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Enum, 0);
        }
        "class_declaration" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Class, 0);
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_ts_outline(c, 1, push);
                }
            }
        }
        "property_signature" | "public_field_definition" => {
            push(
                node.child_by_field_name("name"),
                OutlineItemKind::Property,
                member_depth.max(1),
            );
        }
        "method_signature" | "method_definition" => {
            push(
                node.child_by_field_name("name"),
                OutlineItemKind::Method,
                member_depth.max(1),
            );
        }
        "function_declaration" => {
            let is_top = node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "program" | "export_statement"));
            push(
                node.child_by_field_name("name"),
                OutlineItemKind::Function,
                if is_top { 0 } else { member_depth },
            );
        }
        "lexical_declaration" | "variable_declaration" => {
            let is_top = node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "program" | "export_statement"));
            if is_top {
                for i in 0..node.named_child_count() {
                    if let Some(decl) = node.named_child(i as u32)
                        && decl.kind() == "variable_declarator"
                    {
                        push(decl.child_by_field_name("name"), OutlineItemKind::Variable, 0);
                    }
                }
            }
        }
        _ => {
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_ts_outline(c, member_depth, push);
                }
            }
        }
    }
}

fn visit_js_outline<'a, F>(node: Node<'a>, member_depth: usize, push: &mut F)
where
    F: FnMut(Option<Node<'a>>, OutlineItemKind, usize),
{
    match node.kind() {
        "class_declaration" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Class, 0);
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_js_outline(c, 1, push);
                }
            }
        }
        "field_definition" => {
            push(
                node.child_by_field_name("property"),
                OutlineItemKind::Property,
                member_depth.max(1),
            );
        }
        "method_definition" => {
            push(
                node.child_by_field_name("name"),
                OutlineItemKind::Method,
                member_depth.max(1),
            );
        }
        "function_declaration" => {
            let is_top = node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "program" | "export_statement"));
            push(
                node.child_by_field_name("name"),
                OutlineItemKind::Function,
                if is_top { 0 } else { member_depth },
            );
        }
        "lexical_declaration" | "variable_declaration" => {
            let is_top = node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "program" | "export_statement"));
            if is_top {
                for i in 0..node.named_child_count() {
                    if let Some(decl) = node.named_child(i as u32)
                        && decl.kind() == "variable_declarator"
                    {
                        push(decl.child_by_field_name("name"), OutlineItemKind::Variable, 0);
                    }
                }
            }
        }
        _ => {
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_js_outline(c, member_depth, push);
                }
            }
        }
    }
}

fn visit_python_outline<'a, F>(
    node: Node<'a>,
    inside_class: bool,
    inside_func: bool,
    push: &mut F,
) where
    F: FnMut(Option<Node<'a>>, OutlineItemKind, usize),
{
    match node.kind() {
        "class_definition" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Class, 0);
            if let Some(body) = node.child_by_field_name("body") {
                for i in 0..body.named_child_count() {
                    if let Some(c) = body.named_child(i as u32) {
                        visit_python_outline(c, true, false, push);
                    }
                }
            }
        }
        "function_definition" => {
            let kind = if inside_class {
                OutlineItemKind::Method
            } else {
                OutlineItemKind::Function
            };
            let depth = usize::from(inside_class);
            push(node.child_by_field_name("name"), kind, depth);
            if let Some(body) = node.child_by_field_name("body") {
                for i in 0..body.named_child_count() {
                    if let Some(c) = body.named_child(i as u32) {
                        visit_python_outline(c, inside_class, true, push);
                    }
                }
            }
        }
        "assignment" | "type" => {
            if !inside_func
                && let Some(left) = node.child_by_field_name("left")
                && left.kind() == "identifier"
            {
                let kind = if inside_class {
                    OutlineItemKind::Property
                } else {
                    OutlineItemKind::Variable
                };
                push(Some(left), kind, usize::from(inside_class));
            }
        }
        _ => {
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_python_outline(c, inside_class, inside_func, push);
                }
            }
        }
    }
}

fn visit_go_outline<'a, F>(node: Node<'a>, push: &mut F)
where
    F: FnMut(Option<Node<'a>>, OutlineItemKind, usize),
{
    match node.kind() {
        "type_spec" => {
            let name = node.child_by_field_name("name");
            let ty = node.child_by_field_name("type");
            let kind = if ty.is_some_and(|t| t.kind() == "interface_type") {
                OutlineItemKind::Interface
            } else {
                OutlineItemKind::Struct
            };
            push(name, kind, 0);
            if let Some(ty_node) = ty {
                visit_go_outline(ty_node, push);
            }
        }
        "field_declaration" => {
            if has_direct_ancestor(
                node,
                &["struct_type"],
                &["function_declaration", "method_declaration"],
            ) {
                for i in 0..node.named_child_count() {
                    if let Some(c) = node.named_child(i as u32)
                        && c.kind() == "field_identifier"
                    {
                        push(Some(c), OutlineItemKind::Property, 1);
                    }
                }
            }
        }
        "method_declaration" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Method, 0);
        }
        "function_declaration" => {
            push(node.child_by_field_name("name"), OutlineItemKind::Function, 0);
        }
        "var_spec" | "const_spec" => {
            let is_top = node
                .parent()
                .and_then(|p| p.parent())
                .is_some_and(|gp| gp.kind() == "source_file");
            if is_top {
                push(node.child_by_field_name("name"), OutlineItemKind::Variable, 0);
            }
        }
        _ => {
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_go_outline(c, push);
                }
            }
        }
    }
}

fn has_direct_ancestor(node: Node<'_>, targets: &[&str], stops: &[&str]) -> bool {
    let mut cur = node.parent();
    while let Some(n) = cur {
        let k = n.kind();
        if targets.contains(&k) {
            return true;
        }
        if stops.contains(&k) {
            return false;
        }
        cur = n.parent();
    }
    false
}

fn visit_markdown_outline<'a, F>(node: Node<'a>, text: &str, push: &mut F)
where
    F: FnMut(Option<Node<'a>>, OutlineItemKind, usize),
{
    match node.kind() {
        "atx_heading" => {
            let mut level = 1usize;
            let mut content = None;
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    let k = c.kind();
                    if let Some(rest) = k.strip_prefix("atx_h")
                        && let Some(digit) = rest.chars().next().and_then(|ch| ch.to_digit(10))
                    {
                        level = digit as usize;
                    } else if k == "inline" || k == "heading_content" {
                        content = Some(c);
                    }
                }
            }
            if content.is_none() {
                content = node.child_by_field_name("heading_content");
            }
            push(
                content.or(Some(node)),
                OutlineItemKind::Heading,
                level.saturating_sub(1).min(2),
            );
        }
        // 跳过围栏代码块，避免代码块内的 `# 注释` 被误判为 Markdown 标题。
        "fenced_code_block" | "indented_code_block" => {}
        _ => {
            let _ = node_text(node, text);
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    visit_markdown_outline(c, text, push);
                }
            }
        }
    }
}

// ---------- 非代码区间与括号匹配 ----------

/// 递归收集注释与字符串区间；对模板字符串保留内部插值表达式的代码语义。
fn collect_non_code_nodes(node: Node<'_>, out: &mut Vec<Range<usize>>) {
    let kind = node.kind();
    match kind {
        "comment"
        | "line_comment"
        | "block_comment"
        | "string_literal"
        | "raw_string_literal"
        | "interpreted_string_literal"
        | "char_literal"
        | "rune_literal"
        | "regex"
        | "regex_pattern"
        | "string_fragment"
        | "string_content"
        | "string_start"
        | "string_end"
        | "escape_sequence" => {
            out.push(node.byte_range());
            return;
        }
        "string" | "template_string" => {
            // Python f-string / JS template_string 可能含插值表达式，存在插值时仅忽略外层文本片段。
            let has_interp = (0..node.child_count())
                .filter_map(|i| node.child(i as u32))
                .any(|c| {
                    matches!(
                        c.kind(),
                        "interpolation" | "template_substitution" | "string_content" | "string_fragment"
                    )
                });
            if !has_interp {
                out.push(node.byte_range());
                return;
            }
        }
        _ => {}
    }
    for i in 0..node.child_count() {
        if let Some(child) = node.child(i as u32) {
            collect_non_code_nodes(child, out);
        }
    }
}

/// 在 Markdown 文档中，解析围栏代码块内部的注释与字符串区间供括号跳转跳过。
fn collect_markdown_fenced_non_code(root: Node<'_>, text: &str, out: &mut Vec<Range<usize>>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.kind() == "fenced_code_block" {
            let mut lang_hint = "";
            let mut code_range = None;
            for i in 0..node.named_child_count() {
                if let Some(c) = node.named_child(i as u32) {
                    if c.kind() == "info_string" {
                        lang_hint = node_text(c, text).trim();
                    } else if c.kind() == "code_fence_content" {
                        code_range = Some(c.byte_range());
                    }
                }
            }
            if let Some(cr) = code_range
                && let Some(sub_lang) = resolve_fence_lang(lang_hint)
                && let Some(ts_lang) = sub_lang.language()
            {
                let mut parser = Parser::new();
                if parser.set_language(&ts_lang).is_ok()
                    && let Some(slice) = text.get(cr.clone())
                    && let Some(sub_tree) = parser.parse(slice, None)
                {
                    let mut sub_ranges = Vec::new();
                    collect_non_code_nodes(sub_tree.root_node(), &mut sub_ranges);
                    for r in sub_ranges {
                        out.push((cr.start + r.start)..(cr.start + r.end));
                    }
                }
            }
            continue;
        }
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i as u32) {
                stack.push(child);
            }
        }
    }
}

fn resolve_fence_lang(info: &str) -> Option<Lang> {
    let token = info.split_whitespace().next()?.to_ascii_lowercase();
    match token.as_str() {
        "rust" | "rs" => Some(Lang::Rust),
        "ts" | "tsx" | "typescript" => Some(Lang::TypeScript),
        "js" | "jsx" | "javascript" => Some(Lang::JavaScript),
        "py" | "python" => Some(Lang::Python),
        "go" | "golang" => Some(Lang::Go),
        _ => None,
    }
}

/// 扫描源码中的括号对（跳过非代码区间），同时提供包含括号与不含括号内部两层候选。
fn collect_bracket_pair_ranges(text: &str, ignored: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    for (idx, &b) in text.as_bytes().iter().enumerate() {
        if is_inside(idx, ignored) {
            continue;
        }
        match b {
            b'(' | b'[' | b'{' => stack.push((b, idx)),
            b')' | b']' | b'}' => {
                let expected = match b {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                if let Some(pos) = stack.iter().rposition(|&(open, _)| open == expected) {
                    let (_, open_start) = stack[pos];
                    stack.truncate(pos);
                    ranges.push(open_start..(idx + 1));
                    if idx > open_start + 1 {
                        ranges.push((open_start + 1)..idx);
                    }
                }
            }
            _ => {}
        }
    }
    ranges
}

/// 收集当前行与连续非空自然段作为扩选分层候选。
fn collect_line_and_paragraph_candidates(
    text: &str,
    offset: usize,
    candidates: &mut Vec<Range<usize>>,
) {
    if text.is_empty() {
        return;
    }
    let lines: Vec<(usize, usize)> = {
        let mut out = Vec::new();
        let mut s = 0usize;
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                out.push((s, i));
                s = i + 1;
            }
        }
        out.push((s, text.len()));
        out
    };
    let line_idx = text[..offset.min(text.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        .min(lines.len().saturating_sub(1));

    let (ls, le) = lines[line_idx];
    if ls < le {
        let content = &text[ls..le];
        let indent = content
            .char_indices()
            .find(|&(_, ch)| ch != ' ' && ch != '\t')
            .map(|(i, _)| i)
            .unwrap_or(content.len());
        if ls + indent < le {
            candidates.push((ls + indent)..le);
        }
        candidates.push(ls..le);
    }

    if text[ls..le].trim().is_empty() {
        return;
    }

    let mut p_start = line_idx;
    while p_start > 0 && !text[lines[p_start - 1].0..lines[p_start - 1].1].trim().is_empty() {
        p_start -= 1;
    }
    let mut p_end = line_idx;
    while p_end + 1 < lines.len()
        && !text[lines[p_end + 1].0..lines[p_end + 1].1].trim().is_empty()
    {
        p_end += 1;
    }
    candidates.push(lines[p_start].0..lines[p_end].1);
}

// ---------- 代码格式化（保留注释，AST 非代码感知缩进） ----------

/// 对花括号语言执行保留注释的结构化缩进与空行整理。
fn format_brace_language(
    text: &str,
    non_code: &[Range<usize>],
    indent_unit: &str,
    max_blanks: usize,
) -> String {
    let trailing_nl = text.ends_with('\n');
    let mut lines_out: Vec<String> = Vec::new();
    let mut depth: usize = 0;
    let mut blank_run = 0usize;
    let mut line_start = 0usize;
    let raw_lines: Vec<&str> = text.split('\n').collect();

    for (idx, raw) in raw_lines.iter().enumerate() {
        let line_end = line_start + raw.len();
        let trimmed = raw.trim();

        // 若整行位于多行注释或长字符串内部，保持原缩进（仅去行尾空白）。
        let starts_in_non_code = is_inside(line_start, non_code)
            && !trimmed.starts_with("//")
            && !trimmed.starts_with("/*");

        if trimmed.is_empty() {
            if !lines_out.is_empty() && blank_run < max_blanks && idx + 1 < raw_lines.len() {
                lines_out.push(String::new());
                blank_run += 1;
            }
            line_start = (line_end + 1).min(text.len());
            continue;
        }
        blank_run = 0;

        if starts_in_non_code {
            lines_out.push(raw.trim_end_matches([' ', '\t', '\r']).to_string());
        } else {
            // 行首若为闭括号/闭花括号，先减小缩进层级再排版当前行。
            let leading_closes = trimmed
                .bytes()
                .take_while(|b| matches!(b, b'}' | b')' | b']'))
                .count();
            let line_depth = depth.saturating_sub(leading_closes);
            let mut formatted = String::with_capacity(line_depth * indent_unit.len() + trimmed.len());
            for _ in 0..line_depth {
                formatted.push_str(indent_unit);
            }
            formatted.push_str(trimmed.trim_end_matches('\r'));
            lines_out.push(formatted);
        }

        // 统计本行真实代码括号净变化（跳过注释与字符串）。
        let bytes = text.as_bytes();
        let mut opens = 0usize;
        let mut closes = 0usize;
        for pos in line_start..line_end {
            if is_inside(pos, non_code) {
                continue;
            }
            match bytes[pos] {
                b'{' | b'(' | b'[' => opens += 1,
                b'}' | b')' | b']' => closes += 1,
                _ => {}
            }
        }
        depth = depth.saturating_add(opens).saturating_sub(closes);
        line_start = (line_end + 1).min(text.len());
    }

    let mut out = lines_out.join("\n");
    if trailing_nl && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// 轻量规整行尾空白与多余连续空行（Python / Markdown）。
fn trim_trailing_whitespace_and_blanks(text: &str, max_blanks: usize) -> String {
    let trailing_nl = text.ends_with('\n');
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let mut out_lines: Vec<&str> = Vec::new();
    let mut blank_run = 0usize;

    for (i, raw) in raw_lines.iter().enumerate() {
        let trimmed_end = raw.trim_end_matches([' ', '\t', '\r']);
        if trimmed_end.is_empty() {
            if !out_lines.is_empty() && blank_run < max_blanks && i + 1 < raw_lines.len() {
                out_lines.push("");
                blank_run += 1;
            }
            continue;
        }
        blank_run = 0;
        out_lines.push(trimmed_end);
    }

    let mut out = out_lines.join("\n");
    if trailing_nl && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// 判断字节下标是否落在任一忽略区间内。
fn is_inside(offset: usize, ranges: &[Range<usize>]) -> bool {
    ranges.iter().any(|r| offset >= r.start && offset < r.end)
}

/// 从开括号向后扫描配对闭括号（跳过注释与字符串）。
fn find_matching_forward(
    bytes: &[u8],
    start: usize,
    open: u8,
    close: u8,
    ignored: &[Range<usize>],
) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, &b) in bytes.iter().enumerate().skip(start) {
        if is_inside(idx, ignored) {
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

/// 从闭括号向前扫描配对开括号（跳过注释与字符串）。
fn find_matching_backward(
    bytes: &[u8],
    start: usize,
    open: u8,
    close: u8,
    ignored: &[Range<usize>],
) -> Option<usize> {
    let mut depth = 0usize;
    let mut idx = start + 1;
    while idx > 0 {
        idx -= 1;
        if is_inside(idx, ignored) {
            continue;
        }
        let b = bytes[idx];
        if b == close {
            depth += 1;
        } else if b == open {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

/// 查找字节偏移所在的标识符/单词范围（ASCII 字母数字、`_`、`$` 或非 ASCII 字母数字）。
pub fn word_range_at(text: &str, offset: usize) -> Option<Range<usize>> {
    if text.is_empty() {
        return None;
    }
    let len = text.len();
    let clamped = offset.min(len);

    // 优先看光标右侧字符，若非词字符再回退看左侧字符。
    let mut anchor = if clamped < len {
        clamped
    } else {
        prev_char_boundary(text, clamped)
    };

    if !char_at_is_word(text, anchor) {
        if anchor > 0 {
            let prev = prev_char_boundary(text, anchor);
            if char_at_is_word(text, prev) {
                anchor = prev;
            } else {
                return None;
            }
        } else {
            return None;
        }
    }

    let mut start = anchor;
    while start > 0 {
        let prev = prev_char_boundary(text, start);
        if char_at_is_word(text, prev) {
            start = prev;
        } else {
            break;
        }
    }

    let mut end = next_char_boundary(text, anchor);
    while end < len {
        if char_at_is_word(text, end) {
            end = next_char_boundary(text, end);
        } else {
            break;
        }
    }

    (start < end).then_some(start..end)
}

fn char_at_is_word(text: &str, at: usize) -> bool {
    text.get(at..)
        .and_then(|s| s.chars().next())
        .is_some_and(is_word_char)
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

pub fn prev_char_boundary(text: &str, at: usize) -> usize {
    if at == 0 {
        return 0;
    }
    let mut p = at.min(text.len()) - 1;
    while p > 0 && !text.is_char_boundary(p) {
        p -= 1;
    }
    p
}

pub fn next_char_boundary(text: &str, at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    text[at..]
        .char_indices()
        .nth(1)
        .map(|(i, _)| at + i)
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    const SRC: &str = "fn main() { let x = foo(1, 2); }";

    #[test]
    fn grow_expands_monotonically_with_word_and_inner() {
        let mut ast = AstEngine::new();
        ast.parse(SRC);
        let foo = SRC.find("foo").unwrap();
        let mut cur = foo..foo;
        let mut steps = Vec::new();
        for _ in 0..8 {
            let next = ast.expanded_range(SRC, cur.clone());
            if next == cur {
                break;
            }
            assert!(next.start <= cur.start && next.end >= cur.end);
            steps.push(next.clone());
            cur = next;
        }
        // 第一步选中单词 foo，后续能扩到整份源码。
        assert_eq!(&SRC[steps[0].clone()], "foo");
        assert_eq!(steps.last().unwrap(), &(0..SRC.len()));
    }

    #[test]
    fn bracket_match_skips_strings_and_comments() {
        let code = "fn f() { let s = \"(\"; /* ) */ return; }";
        let mut ast = AstEngine::new();
        ast.parse(code);
        // 光标在 return 前，跳外层左括号应跳过字符串里的 "("，命中真正的 "{"。
        let ret = code.find("return").unwrap();
        let open = ast.enclosing_open_bracket(code, ret).unwrap();
        assert_eq!(open, code.find('{').unwrap());
        // 匹配该 "{" 应跳过注释里的 ")"，命中末尾 "}"。
        let m = ast.matching_bracket(code, open).unwrap();
        assert_eq!(m.close, code.rfind('}').unwrap());
    }

    #[test]
    fn extracts_outline_across_languages_and_skips_fenced_markdown_comments() {
        for &lang in &[
            Lang::Rust,
            Lang::TypeScript,
            Lang::JavaScript,
            Lang::Python,
            Lang::Go,
            Lang::Markdown,
        ] {
            let src = sample::sample_for(lang);
            let mut ast = AstEngine::new();
            ast.set_lang(lang);
            ast.parse(src);
            let items = ast.outline_items(src);
            assert!(!items.is_empty(), "{} 大纲不应为空", lang.label());
            if lang == Lang::Markdown {
                assert!(
                    !items.iter().any(|i| i.name.contains("启动本地构建")),
                    "Markdown 围栏代码块里的 # 注释不应进入大纲"
                );
            }
        }

        let mut plain = AstEngine::new();
        plain.set_lang(Lang::PlainText);
        let p_src = sample::sample_for(Lang::PlainText);
        plain.parse(p_src);
        assert!(plain.outline_items(p_src).is_empty());
    }

    #[test]
    fn plain_text_expands_word_line_paragraph_full() {
        let mut ast = AstEngine::new();
        ast.set_lang(Lang::PlainText);
        let text = "hello world\nsecond line\n\nother para";
        ast.parse(text);
        let pos = text.find("world").unwrap() + 1;
        let s1 = ast.expanded_range(text, pos..pos);
        assert_eq!(&text[s1.clone()], "world");
        let s2 = ast.expanded_range(text, s1);
        assert_eq!(&text[s2.clone()], "hello world");
        let s3 = ast.expanded_range(text, s2);
        assert_eq!(&text[s3.clone()], "hello world\nsecond line");
        let s4 = ast.expanded_range(text, s3);
        assert_eq!(&text[s4], text);
    }

    #[test]
    fn format_document_reindents_and_preserves_comments() {
        let messy = "fn demo() {\n// keep \"{\" comment\nlet x = 1;\n}\n";
        let mut ast = AstEngine::new();
        ast.set_lang(Lang::Rust);
        ast.parse(messy);
        let formatted = ast.format_document(messy).unwrap();
        assert_eq!(
            formatted,
            "fn demo() {\n    // keep \"{\" comment\n    let x = 1;\n}\n"
        );
    }

    #[test]
    fn expand_selection_after_open_brace_selects_inner_then_block_not_header_line() {
        let ts_code = "export class OrderRenderer {\n  format() {}\n}\n";
        let mut ast = AstEngine::new();
        ast.set_lang(Lang::TypeScript);
        ast.parse(ts_code);

        // 光标紧贴 `{` 右侧：`export class OrderRenderer {|`
        let after_brace = ts_code.find('{').unwrap() + 1;
        let step1 = ast.expanded_range(ts_code, after_brace..after_brace);
        assert_eq!(&ts_code[step1.clone()], "\n  format() {}\n");

        let step2 = ast.expanded_range(ts_code, step1);
        assert_eq!(&ts_code[step2.clone()], "{\n  format() {}\n}");

        let step3 = ast.expanded_range(ts_code, step2);
        assert_eq!(&ts_code[step3.clone()], "class OrderRenderer {\n  format() {}\n}");

        let step4 = ast.expanded_range(ts_code, step3);
        assert_eq!(
            &ts_code[step4],
            "export class OrderRenderer {\n  format() {}\n}"
        );

        // 光标紧贴 `{` 左侧：不应选中孤立 `{` 或半截标题行，应直接选中 `{ ... }` 块
        let before_brace = ts_code.find('{').unwrap();
        let left_step1 = ast.expanded_range(ts_code, before_brace..before_brace);
        assert_eq!(&ts_code[left_step1], "{\n  format() {}\n}");

        // 光标紧贴尾 `}` 左侧（仍在 `{}` 内）应先选中 `{}` 内部，再选中 `{ ... }` 块；右侧应直接选中 `{ ... }` 块
        let before_close = ts_code.rfind('}').unwrap();
        let close_inner = ast.expanded_range(ts_code, before_close..before_close);
        assert_eq!(&ts_code[close_inner.clone()], "\n  format() {}\n");
        let close_block = ast.expanded_range(ts_code, close_inner);
        assert_eq!(&ts_code[close_block], "{\n  format() {}\n}");

        let after_close = before_close + 1;
        let after_close_block = ast.expanded_range(ts_code, after_close..after_close);
        assert_eq!(&ts_code[after_close_block], "{\n  format() {}\n}");
    }

    #[test]
    fn expand_selection_skips_paragraph_that_crosses_ast_block_with_blank_line() {
        let rust_code = "struct Foo {\n    a: i32,\n\n    b: i32,\n}\n";
        let mut ast = AstEngine::new();
        ast.set_lang(Lang::Rust);
        ast.parse(rust_code);

        // 在 `a` 前的空白处（无 word 命中），不应该选中跨了 `{` 的半截段落 `struct Foo {\n    a: i32,`
        let pos = rust_code.find("a: i32").unwrap();
        let s1 = ast.expanded_range(rust_code, pos..pos);
        assert_eq!(&rust_code[s1.clone()], "a");
        let s2 = ast.expanded_range(rust_code, s1);
        assert_eq!(&rust_code[s2.clone()], "a: i32");
        let s3 = ast.expanded_range(rust_code, s2);
        // field_declaration 之后应直接扩到 `{ ... }` 内部或 `{ ... }` 块，而不是半截段落
        assert!(!rust_code[s3].starts_with("struct Foo {\n"));
    }
}
