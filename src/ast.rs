//! 基于 tree-sitter 的 AST 选区：沿语法树在父/子节点间逐级扩大与缩减。

use tree_sitter::{Language, Node, Parser, Tree};

/// 支持的语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    JavaScript,
    TypeScript,
    Python,
}

impl Lang {
    pub fn label(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::JavaScript => "JavaScript",
            Lang::TypeScript => "TypeScript",
            Lang::Python => "Python",
        }
    }

    pub fn all() -> &'static [Lang] {
        &[Lang::Rust, Lang::JavaScript, Lang::TypeScript, Lang::Python]
    }

    pub fn next(self) -> Lang {
        let all = Lang::all();
        let i = all.iter().position(|l| *l == self).unwrap_or(0);
        all[(i + 1) % all.len()]
    }

    fn language(self) -> Language {
        match self {
            Lang::Rust => Language::new(tree_sitter_rust::LANGUAGE),
            Lang::JavaScript => Language::new(tree_sitter_javascript::LANGUAGE),
            Lang::TypeScript => Language::new(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
            Lang::Python => Language::new(tree_sitter_python::LANGUAGE),
        }
    }

    /// syntect 语法名。
    pub fn syntax_name(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::JavaScript => "JavaScript",
            Lang::TypeScript => "TypeScript",
            Lang::Python => "Python",
        }
    }
}

/// 维护当前解析树与 AST 选区所在的节点字节范围。
pub struct AstController {
    pub lang: Lang,
    tree: Option<Tree>,
    /// 当前选区节点范围；`None` 表示从光标处重新定位。
    current: Option<std::ops::Range<usize>>,
}

impl AstController {
    pub fn new() -> Self {
        AstController {
            lang: Lang::Rust,
            tree: None,
            current: None,
        }
    }

    pub fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        self.tree = None;
        self.current = None;
    }

    pub fn parse(&mut self, text: &str) {
        let mut parser = Parser::new();
        if parser.set_language(&self.lang.language()).is_err() {
            self.tree = None;
            return;
        }
        self.tree = parser.parse(text, None);
        // 文本变化后当前节点可能失效，重置。
        self.current = None;
    }

    /// 找到包含 `offset` 的最小命名节点。
    fn node_at<'t>(&self, root: Node<'t>, offset: usize) -> Node<'t> {
        root.named_descendant_for_byte_range(offset, offset)
            .unwrap_or(root)
    }

    /// 找到覆盖整个 `[start, end)` 范围的最小命名节点，作为逐级扩缩的锚点。
    ///
    /// 不能只用起点处的叶子：那样取到的父节点恰好是当前节点，会被当成包装节点跳过，
    /// 导致选区在「叶子 ↔ 当前节点」之间来回跳而无法向外扩。
    fn node_covering<'t>(&self, root: Node<'t>, start: usize, end: usize) -> Node<'t> {
        let last = end.saturating_sub(1).max(start);
        root.named_descendant_for_byte_range(start, last)
            .unwrap_or(root)
    }

    /// 沿祖先链向上找第一个 byte_range 真正变大的节点。
    fn parent_wider<'t>(&self, mut node: Node<'t>) -> Node<'t> {
        while let Some(parent) = node.parent() {
            if parent.byte_range() != node.byte_range() {
                return parent;
            }
            node = parent;
        }
        node
    }

    /// 逐级扩大：先定位覆盖当前整段范围的节点，再向外走一层；首次从光标所在词开始。
    pub fn grow(&mut self, text: &str, offset: usize) -> (usize, usize) {
        let Some(tree) = &self.tree else {
            self.parse(text);
            return (offset, offset);
        };
        let root = tree.root_node();
        let node = match &self.current {
            Some(r) => {
                let anchor = self.node_covering(root, r.start, r.end.min(text.len()));
                self.parent_wider(anchor)
            }
            None => self.node_at(root, offset.min(text.len())),
        };
        let range = node.byte_range();
        self.current = Some(range.clone());
        (range.start.min(text.len()), range.end.min(text.len()))
    }

    /// 逐级缩减：以覆盖当前范围的节点为锚点，向内走一层命名子节点；
    /// 优先选覆盖起点且范围严格更小的子节点，否则选范围最大的严格更小子节点。
    pub fn shrink(&mut self, text: &str, offset: usize) -> (usize, usize) {
        let Some(tree) = &self.tree else {
            self.parse(text);
            return (offset, offset);
        };
        let root = tree.root_node();
        let (node, start) = match &self.current {
            Some(r) => (
                self.node_covering(root, r.start, r.end.min(text.len())),
                r.start,
            ),
            None => (self.node_at(root, offset.min(text.len())), offset.min(text.len())),
        };
        let own = node.byte_range();
        let children: Vec<Node<'_>> = (0..node.named_child_count())
            .filter_map(|i| node.named_child(i as u32))
            .filter(|c| {
                let r = c.byte_range();
                r != own && r.start >= own.start && r.end <= own.end
            })
            .collect();
        let chosen = children
            .iter()
            .copied()
            .find(|c| c.start_byte() <= start && c.end_byte() >= start)
            .or_else(|| children.iter().copied().max_by_key(|c| c.end_byte() - c.start_byte()))
            .unwrap_or(node);
        let range = chosen.byte_range();
        self.current = Some(range.clone());
        (range.start.min(text.len()), range.end.min(text.len()))
    }

    /// 当前语言的语法树（供将来更多用途）。
    #[allow(dead_code)]
    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    /// 当前 AST 选区节点的字节范围，供绘制高亮。
    pub fn current_range(&self) -> Option<std::ops::Range<usize>> {
        self.current.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "fn main() { let x = foo(1, 2); }";

    #[test]
    fn grow_expands_monotonically() {
        let mut ast = AstController::new();
        ast.parse(SRC);
        // foo 的起始字节
        let foo = SRC.find("foo").unwrap();
        let mut prev_start = usize::MAX;
        let mut prev_end = usize::MIN;
        for _ in 0..5 {
            let (s, e) = ast.grow(SRC, foo);
            assert!(
                s <= prev_start && e >= prev_end,
                "扩大未单调向外: 上一步 {}..{} 这一步 {}..{}",
                prev_start,
                prev_end,
                s,
                e
            );
            prev_start = s;
            prev_end = e;
        }
        // 扩到根时覆盖整段源码
        assert_eq!(prev_start, 0);
        assert_eq!(prev_end, SRC.len());
    }

    #[test]
    fn shrink_after_grow_steps_in() {
        let mut ast = AstController::new();
        ast.parse(SRC);
        let foo = SRC.find("foo").unwrap();
        // 连续扩大若干层
        for _ in 0..3 {
            ast.grow(SRC, foo);
        }
        let before = ast.current_range().unwrap();
        let (s, e) = ast.shrink(SRC, foo);
        assert!(
            s > before.start || e < before.end,
            "缩减未缩小: {:?} -> {}..{}",
            before,
            s,
            e
        );
    }
}
