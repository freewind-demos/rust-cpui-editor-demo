//! 自绘编辑器内核：文本缓冲、多光标与选区、IDEA 可逆列光标、AST/括号/匹配项可逆历史栈、
//! 行编辑、智能行注释、结构化格式化、大纲状态、GotoLine 与带选项的查找替换。
//!
//! 位置统一采用 UTF-8 字节偏移；所有光标移动与文本修改均通过字符边界辅助函数保证安全性。

use std::collections::BTreeSet;
use std::ops::Range;

use crate::ast::{
    AstEngine, Lang, LanguageCapabilities, OutlineItem, is_word_char, next_char_boundary,
    prev_char_boundary, word_range_at,
};
use crate::keymap::Action;
use crate::sample;

/// 单个光标/选区：`anchor` 为固定端，`head` 为活动端；两者相等表示空选区（折叠光标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub anchor: usize,
    pub head: usize,
}

impl Cursor {
    /// 创建一个折叠光标。
    pub fn new(at: usize) -> Cursor {
        Cursor {
            anchor: at,
            head: at,
        }
    }

    /// 返回规范化后的选区字节范围 `[start, end)`。
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// 选区是否为空。
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// IDEA 风格可逆列光标扩展锚点：记录起始锚点行、当前活动行与目标列（字符列）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnCaretAnchor {
    pub anchor_line: usize,
    pub head_line: usize,
    pub column: usize,
}

/// 当前激活的交互浮层（决定 `Esc` 优先关闭浮层还是折叠选区/多光标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveOverlay {
    #[default]
    None,
    Find,
    Replace,
    GotoLine,
    Outline,
}

/// 导航后按需保留哪一条可逆历史栈。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeepStack {
    None,
    Column,
    Selection,
    Bracket,
    Occurrence,
}

/// 撤销/重做快照。
#[derive(Clone)]
struct Snapshot {
    text: String,
    cursors: Vec<Cursor>,
}

/// 查找与替换状态（支持大小写敏感与全词匹配）。
pub struct FindState {
    pub visible: bool,
    pub replace_mode: bool,
    pub query: String,
    pub replacement: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub matches: Vec<Range<usize>>,
    pub active_index: Option<usize>,
}

impl Default for FindState {
    fn default() -> Self {
        FindState {
            visible: false,
            replace_mode: false,
            query: String::new(),
            replacement: String::new(),
            case_sensitive: true,
            whole_word: false,
            matches: Vec::new(),
            active_index: None,
        }
    }
}

/// 跳转到指定行浮层状态（支持 `line` 或 `line:col`）。
#[derive(Default)]
pub struct GotoLineState {
    pub visible: bool,
    pub input: String,
}

/// 文件结构大纲状态。
#[derive(Default)]
pub struct OutlineState {
    pub open: bool,
    pub items: Vec<OutlineItem>,
    pub active_index: Option<usize>,
    pub filter: String,
    pub selected_index: usize,
}

/// 编辑器完整状态机。
pub struct Editor {
    pub text: String,
    /// 全部光标列表（按位置升序保持非重叠，至少保留 1 个光标）。
    pub cursors: Vec<Cursor>,
    /// 当前激活浮层上下文。
    pub active_overlay: ActiveOverlay,
    /// IDEA 可逆列扩展状态（普通移动/点击/输入后清空）。
    column_caret_anchor: Option<ColumnCaretAnchor>,
    /// AST 扩大选区历史栈，缩小选区时按原路出栈回退。
    selection_history: Vec<Cursor>,
    /// 跳向外层左括号历史栈，内收左括号时按原路出栈回退。
    bracket_history: Vec<Cursor>,
    /// 逐个选中匹配项历史栈，回退上一个匹配时出栈恢复。
    occurrence_history: Vec<Vec<Cursor>>,
    /// 自动计算的全篇相同词/选中文本高亮范围（出现次数 >= 2 时显示）。
    pub occurrence_ranges: Vec<Range<usize>>,
    /// 实时光标处配对括号高亮范围（最多 2 个 1 字节范围）。
    pub bracket_highlights: Vec<Range<usize>>,
    /// 当前光标处最小命名 AST 节点类型名。
    pub ast_node_type: String,
    /// 查找与替换状态。
    pub find: FindState,
    /// 跳转到指定行状态。
    pub goto_line: GotoLineState,
    /// 大纲状态。
    pub outline: OutlineState,
    /// Tree-sitter AST 引擎。
    pub ast: AstEngine,
    /// 最近一次操作提示（显示在顶部状态栏）。
    pub status: String,
    /// 标记是否需要视图把主光标滚入可视区。
    pub needs_scroll_to_caret: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Default for Editor {
    fn default() -> Self {
        let mut ed = Editor {
            text: String::from(sample::sample_for(Lang::Rust)),
            cursors: vec![Cursor::new(0)],
            active_overlay: ActiveOverlay::None,
            column_caret_anchor: None,
            selection_history: Vec::new(),
            bracket_history: Vec::new(),
            occurrence_history: Vec::new(),
            occurrence_ranges: Vec::new(),
            bracket_highlights: Vec::new(),
            ast_node_type: String::from("-"),
            find: FindState::default(),
            goto_line: GotoLineState::default(),
            outline: OutlineState::default(),
            ast: AstEngine::new(),
            status: String::from("就绪"),
            needs_scroll_to_caret: false,
            undo: Vec::new(),
            redo: Vec::new(),
        };
        ed.refresh_after_text_change();
        ed
    }
}

impl Editor {
    /// 返回主光标（用于状态栏行号显示与视口跟随）。
    pub fn main_cursor(&self) -> Cursor {
        self.cursors[0]
    }

    /// 返回当前语言能力集。
    pub fn capabilities(&self) -> LanguageCapabilities {
        self.ast.lang.capabilities()
    }

    /// 返回主光标选区范围。
    #[cfg(test)]
    pub fn main_range(&self) -> Range<usize> {
        self.main_cursor().range()
    }

    fn clear_transient_stacks(&mut self, keep: KeepStack) {
        if keep != KeepStack::Column {
            self.column_caret_anchor = None;
        }
        if keep != KeepStack::Selection {
            self.selection_history.clear();
        }
        if keep != KeepStack::Bracket {
            self.bracket_history.clear();
        }
        if keep != KeepStack::Occurrence {
            self.occurrence_history.clear();
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            cursors: self.cursors.clone(),
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.text = s.text;
        self.cursors = s.cursors;
        self.clear_transient_stacks(KeepStack::None);
        self.normalize_cursors();
        self.refresh_after_text_change();
        self.needs_scroll_to_caret = true;
    }

    /// 提交一次可撤销修改：先保存当前快照，再执行闭包并刷新全部派生状态。
    fn edit<F: FnOnce(&mut Editor)>(&mut self, f: F) {
        self.undo.push(self.snapshot());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.clear_transient_stacks(KeepStack::None);
        f(self);
        self.normalize_cursors();
        self.refresh_after_text_change();
        self.needs_scroll_to_caret = true;
    }

    /// 规范化光标集合：裁剪越界、按位置排序、合并重叠区间并保证至少有一个光标。
    fn normalize_cursors(&mut self) {
        let len = self.text.len();
        if self.cursors.is_empty() {
            self.cursors.push(Cursor::new(0));
            return;
        }
        for c in &mut self.cursors {
            c.anchor = clamp_to_char_boundary(&self.text, c.anchor.min(len));
            c.head = clamp_to_char_boundary(&self.text, c.head.min(len));
        }
        self.cursors.sort_by_key(|c| (c.range().start, c.range().end));

        let mut merged: Vec<Cursor> = Vec::with_capacity(self.cursors.len());
        for c in self.cursors.drain(..) {
            if let Some(last) = merged.last_mut() {
                let lr = last.range();
                let cr = c.range();
                let prev_empty = lr.start == lr.end;
                let cur_empty = cr.start == cr.end;
                let overlaps = if prev_empty && cur_empty {
                    lr.start == cr.start
                } else if prev_empty || cur_empty {
                    cr.start >= lr.start && cr.end <= lr.end
                } else {
                    cr.start <= lr.end
                };
                if overlaps {
                    let s = lr.start.min(cr.start);
                    let e = lr.end.max(cr.end);
                    let backward = last.head < last.anchor || c.head < c.anchor;
                    *last = if backward {
                        Cursor { anchor: e, head: s }
                    } else {
                        Cursor { anchor: s, head: e }
                    };
                    continue;
                }
            }
            merged.push(c);
        }
        if merged.is_empty() {
            merged.push(Cursor::new(0));
        }
        self.cursors = merged;
    }

    /// 文本变化后重新解析 AST，并同步大纲、查找高亮、同词高亮与括号高亮。
    pub fn refresh_after_text_change(&mut self) {
        self.ast.parse(&self.text);
        self.outline.items = self.ast.outline_items(&self.text);
        if self.outline.items.is_empty() && self.outline.open {
            self.outline.open = false;
            if self.active_overlay == ActiveOverlay::Outline {
                self.active_overlay = ActiveOverlay::None;
            }
        }
        self.recompute_find_matches();
        self.refresh_selection_decorations();
    }

    /// 选区/光标变化后刷新 AST 上下文、大纲活跃项、配对括号高亮与同词全篇高亮。
    pub fn refresh_selection_decorations(&mut self) {
        let primary = self.main_cursor();
        let pr = primary.range();
        self.ast_node_type = self.ast.current_node_type(pr.start, pr.end);
        self.outline.active_index = compute_active_outline_index(&self.outline.items, primary.head);

        // 1. 配对括号实时高亮。
        self.bracket_highlights.clear();
        if let Some(m) = self.ast.matching_bracket(&self.text, primary.head) {
            self.bracket_highlights.push(m.open..(m.open + 1));
            self.bracket_highlights.push(m.close..(m.close + 1));
        }

        // 2. 选中文本或光标所在单词在全文出现 >= 2 次时自动高亮。
        self.occurrence_ranges = self.compute_occurrence_ranges(primary);
    }

    fn compute_occurrence_ranges(&self, primary: Cursor) -> Vec<Range<usize>> {
        let target = if !primary.is_empty() {
            Some(primary.range())
        } else {
            word_range_at(&self.text, primary.head)
        };
        let Some(range) = target else {
            return Vec::new();
        };
        if range.is_empty() || range.end > self.text.len() {
            return Vec::new();
        }
        let needle = &self.text[range];
        if needle.trim().is_empty() || needle.contains('\n') {
            return Vec::new();
        }
        let matches = search_ranges(&self.text, needle);
        if matches.len() >= 2 {
            matches
        } else {
            Vec::new()
        }
    }

    // ---------- 行/列辅助 ----------

    /// 返回 `offset` 所在行的字节范围（含末尾 `\n`）。
    pub fn line_range(&self, offset: usize) -> Range<usize> {
        line_range_in(&self.text, offset)
    }

    /// 返回 `offset` 所在行号（0 起）。
    pub fn line_index(&self, offset: usize) -> usize {
        let off = offset.min(self.text.len());
        self.text[..off].bytes().filter(|&b| b == b'\n').count()
    }

    /// 返回指定行号的起始字节偏移。
    pub fn line_start_index(&self, line: usize) -> usize {
        line_start_in(&self.text, line)
    }

    /// 总行数（含末尾换行符产生的空尾行）。
    pub fn line_count(&self) -> usize {
        self.text.bytes().filter(|&b| b == b'\n').count() + 1
    }

    fn col_to_byte(&self, line_start: usize, col: usize) -> usize {
        col_to_byte_in(&self.text, line_start, col)
    }

    fn byte_to_col(&self, line_start: usize, offset: usize) -> usize {
        let s = line_start.min(self.text.len());
        let e = offset.min(self.text.len()).max(s);
        self.text[s..e].chars().count()
    }

    /// 计算某字节偏移对应的 `(line, col)`（0 起）。
    pub fn position_of(&self, offset: usize) -> (usize, usize) {
        let off = offset.min(self.text.len());
        let line = self.line_index(off);
        let start = self.line_start_index(line);
        (line, self.byte_to_col(start, off))
    }

    /// 收集当前所有光标和选区覆盖到的唯一行号（升序）。
    fn unique_selected_lines(&self) -> Vec<usize> {
        let mut set = BTreeSet::new();
        for c in &self.cursors {
            let r = c.range();
            let start_line = self.line_index(r.start);
            let mut end_line = self.line_index(r.end);
            if r.end > r.start && r.end == self.line_start_index(end_line) {
                end_line = end_line.saturating_sub(1);
            }
            for l in start_line..=end_line.max(start_line) {
                set.insert(l);
            }
        }
        set.into_iter().collect()
    }

    // ---------- 基础光标移动（全部支持多光标同步与 Shift 扩选） ----------

    /// 基本方向左移（支持多光标与 Shift 扩选）。
    pub fn move_left(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let text = &self.text;
        for c in &mut self.cursors {
            if !extend && !c.is_empty() {
                let at = c.range().start;
                *c = Cursor::new(at);
            } else {
                let at = prev_char_boundary(text, c.head);
                update_cursor_pos(c, at, extend);
            }
        }
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    /// 基本方向右移（支持多光标与 Shift 扩选）。
    pub fn move_right(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let text = &self.text;
        for c in &mut self.cursors {
            if !extend && !c.is_empty() {
                let at = c.range().end;
                *c = Cursor::new(at);
            } else {
                let at = next_char_boundary(text, c.head);
                update_cursor_pos(c, at, extend);
            }
        }
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    /// 基本方向上移（支持多光标与 Shift 扩选）。
    pub fn move_up(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let mut next = Vec::with_capacity(self.cursors.len());
        for c in &self.cursors {
            let line = self.line_index(c.head);
            let at = if line == 0 {
                if extend { 0 } else { c.head }
            } else {
                let cur_start = self.line_start_index(line);
                let col = self.byte_to_col(cur_start, c.head);
                let prev_start = self.line_start_index(line - 1);
                self.col_to_byte(prev_start, col)
            };
            let mut updated = *c;
            update_cursor_pos(&mut updated, at, extend);
            next.push(updated);
        }
        self.cursors = next;
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    /// 基本方向下移（支持多光标与 Shift 扩选）。
    pub fn move_down(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let total = self.line_count();
        let mut next = Vec::with_capacity(self.cursors.len());
        for c in &self.cursors {
            let line = self.line_index(c.head);
            let at = if line + 1 >= total {
                if extend { self.text.len() } else { c.head }
            } else {
                let cur_start = self.line_start_index(line);
                let col = self.byte_to_col(cur_start, c.head);
                let next_start = self.line_start_index(line + 1);
                self.col_to_byte(next_start, col)
            };
            let mut updated = *c;
            update_cursor_pos(&mut updated, at, extend);
            next.push(updated);
        }
        self.cursors = next;
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    /// IDEA Smart Home：若不在首个非空白字符处，先跳到首个非空白字符；若已在，则跳到第 0 列（支持多光标）。
    fn move_line_start(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let mut next = Vec::with_capacity(self.cursors.len());
        for c in &self.cursors {
            let r = self.line_range(c.head);
            let content = self.text[r.clone()].trim_end_matches(['\n', '\r']);
            let leading_bytes = content
                .char_indices()
                .find(|&(_, ch)| ch != ' ' && ch != '\t')
                .map(|(i, _)| i)
                .unwrap_or(content.len());
            let smart_pos = r.start + leading_bytes;
            let target = if c.head == smart_pos {
                r.start
            } else {
                smart_pos
            };
            let mut updated = *c;
            update_cursor_pos(&mut updated, target, extend);
            next.push(updated);
        }
        self.cursors = next;
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    /// 跳到当前行尾（换行符之前，支持多光标）。
    fn move_line_end(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let mut next = Vec::with_capacity(self.cursors.len());
        for c in &self.cursors {
            let r = self.line_range(c.head);
            let target = line_content_end_in(&self.text, &r);
            let mut updated = *c;
            update_cursor_pos(&mut updated, target, extend);
            next.push(updated);
        }
        self.cursors = next;
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    fn move_file_start(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let mut c = self.main_cursor();
        update_cursor_pos(&mut c, 0, extend);
        self.cursors = vec![c];
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    fn move_file_end(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let end = self.text.len();
        let mut c = *self.cursors.last().unwrap_or(&Cursor::new(0));
        update_cursor_pos(&mut c, end, extend);
        self.cursors = vec![c];
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    /// 前跳一个词（按空白 / 词字符 / 标点分段，支持多光标与 Shift 扩选）。
    fn move_word_left(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let text = &self.text;
        for c in &mut self.cursors {
            let pos = step_word_left(text, c.head);
            update_cursor_pos(c, pos, extend);
        }
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    /// 后跳一个词（按空白 / 词字符 / 标点分段，支持多光标与 Shift 扩选）。
    fn move_word_right(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let text = &self.text;
        for c in &mut self.cursors {
            let pos = step_word_right(text, c.head);
            update_cursor_pos(c, pos, extend);
        }
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
    }

    // ---------- 基础文本输入与删除（全部多光标同步） ----------

    /// 在所有光标/选区位置同时插入文本。
    pub fn insert_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.edit(|ed| {
            let norm = std::mem::take(&mut ed.cursors);
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(norm.len());
            let mut delta: isize = 0;

            for c in norm {
                let r = c.range();
                let start = (r.start as isize + delta) as usize;
                let end = (r.end as isize + delta) as usize;
                text.replace_range(start..end, s);
                let caret = start + s.len();
                next.push(Cursor::new(caret));
                delta += s.len() as isize - (r.end - r.start) as isize;
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = format!("输入 {} 字符", s.chars().count());
        });
    }

    /// 在所有光标处插入换行并继承各自所在行的前导缩进。
    pub fn enter_with_indent(&mut self) {
        self.edit(|ed| {
            let norm = std::mem::take(&mut ed.cursors);
            let orig_text = ed.text.clone();
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(norm.len());
            let mut delta: isize = 0;

            for c in norm {
                let r = c.range();
                let indent = line_indent_in(&orig_text, r.start);
                let insertion = format!("\n{indent}");
                let start = (r.start as isize + delta) as usize;
                let end = (r.end as isize + delta) as usize;
                text.replace_range(start..end, &insertion);
                let caret = start + insertion.len();
                next.push(Cursor::new(caret));
                delta += insertion.len() as isize - (r.end - r.start) as isize;
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = String::from("换行");
        });
    }

    /// 对所有光标执行退格或前向删除。
    pub fn delete_selection_or_char(&mut self, forward: bool) {
        let can_delete = self.cursors.iter().any(|c| {
            !c.is_empty()
                || if forward {
                    c.head < self.text.len()
                } else {
                    c.head > 0
                }
        });
        if !can_delete {
            return;
        }

        self.edit(|ed| {
            let norm = std::mem::take(&mut ed.cursors);
            let orig = ed.text.clone();
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(norm.len());
            let mut delta: isize = 0;
            let mut last_orig_end = 0usize;

            for c in norm {
                let (raw_s, raw_e) = if !c.is_empty() {
                    let r = c.range();
                    (r.start, r.end)
                } else if forward {
                    (c.head, next_char_boundary(&orig, c.head))
                } else {
                    (prev_char_boundary(&orig, c.head), c.head)
                };
                let raw_s = raw_s.max(last_orig_end);
                let raw_e = raw_e.max(raw_s);
                last_orig_end = raw_e;

                let s = (raw_s as isize + delta) as usize;
                let e = (raw_e as isize + delta) as usize;
                if s < e {
                    text.replace_range(s..e, "");
                    delta -= (e - s) as isize;
                }
                next.push(Cursor::new(s));
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = String::from(if forward { "向前删除" } else { "退格删除" });
        });
    }

    /// 按词向前或向后删除（`Alt+Backspace` / `Alt+Delete`）。
    pub fn delete_word(&mut self, forward: bool) {
        let can_delete = self.cursors.iter().any(|c| {
            !c.is_empty()
                || if forward {
                    c.head < self.text.len()
                } else {
                    c.head > 0
                }
        });
        if !can_delete {
            return;
        }

        self.edit(|ed| {
            let norm = std::mem::take(&mut ed.cursors);
            let orig = ed.text.clone();
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(norm.len());
            let mut delta: isize = 0;
            let mut last_orig_end = 0usize;

            for c in norm {
                let (raw_s, raw_e) = if !c.is_empty() {
                    let r = c.range();
                    (r.start, r.end)
                } else if forward {
                    (c.head, step_word_right(&orig, c.head))
                } else {
                    (step_word_left(&orig, c.head), c.head)
                };
                let raw_s = raw_s.max(last_orig_end);
                let raw_e = raw_e.max(raw_s);
                last_orig_end = raw_e;

                let s = (raw_s as isize + delta) as usize;
                let e = (raw_e as isize + delta) as usize;
                if s < e {
                    text.replace_range(s..e, "");
                    delta -= (e - s) as isize;
                }
                next.push(Cursor::new(s));
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = String::from(if forward { "向后删词" } else { "向前删词" });
        });
    }

    /// 缩进或反缩进所有选中行（`Cmd+T` / `Shift+Cmd+T`）。
    pub fn indent_selections(&mut self, unindent: bool) {
        self.edit(|ed| {
            let orig = ed.text.clone();
            let old_cursors = std::mem::take(&mut ed.cursors);
            let lines = ed.unique_selected_lines_for(&orig, &old_cursors);
            let mut buf: Vec<String> = orig.split('\n').map(str::to_string).collect();
            let mut deltas: Vec<(usize, isize)> = Vec::new();

            for &idx in &lines {
                if idx >= buf.len() {
                    continue;
                }
                if unindent {
                    let mut remove = 0usize;
                    if buf[idx].starts_with('\t') {
                        remove = 1;
                    } else {
                        for b in buf[idx].bytes().take(4) {
                            if b == b' ' {
                                remove += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    if remove > 0 {
                        buf[idx].drain(..remove);
                        deltas.push((idx, -(remove as isize)));
                    }
                } else {
                    buf[idx].insert_str(0, "    ");
                    deltas.push((idx, 4));
                }
            }

            let new_text = buf.join("\n");
            let adjust = |offset: usize| -> usize {
                let off = offset.min(orig.len());
                let line = orig[..off].bytes().filter(|&b| b == b'\n').count();
                let start = line_start_in(&orig, line);
                let col = orig[start..off].chars().count();
                let d = deltas
                    .iter()
                    .find(|&&(l, _)| l == line)
                    .map(|&(_, d)| d)
                    .unwrap_or(0);
                let next_col = (col as isize + d).max(0) as usize;
                let new_start = line_start_in(&new_text, line);
                col_to_byte_in(&new_text, new_start, next_col)
            };

            ed.cursors = old_cursors
                .into_iter()
                .map(|c| Cursor {
                    anchor: adjust(c.anchor),
                    head: adjust(c.head),
                })
                .collect();
            ed.text = new_text;
            ed.status = String::from(if unindent { "减少缩进" } else { "增加缩进" });
        });
    }

    fn unique_selected_lines_for(&self, text: &str, cursors: &[Cursor]) -> Vec<usize> {
        let mut set = BTreeSet::new();
        for c in cursors {
            let r = c.range();
            let start_line = text[..r.start.min(text.len())]
                .bytes()
                .filter(|&b| b == b'\n')
                .count();
            let mut end_line = text[..r.end.min(text.len())]
                .bytes()
                .filter(|&b| b == b'\n')
                .count();
            if r.end > r.start && r.end == line_start_in(text, end_line) {
                end_line = end_line.saturating_sub(1);
            }
            for l in start_line..=end_line.max(start_line) {
                set.insert(l);
            }
        }
        set.into_iter().collect()
    }

    /// 撤销一步。
    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
            self.status = String::from("撤销");
        }
    }

    /// 重做一步。
    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
            self.status = String::from("重做");
        }
    }

    /// 判断是否存在非空选区。
    pub fn has_any_selection(&self) -> bool {
        self.cursors.iter().any(|c| !c.is_empty())
    }

    /// 读取应写入系统剪贴板的文本：有非空选区时按选区顺序拼接；
    /// 全部光标折叠时按 IDEA 惯例复制去重后的整行，每行带末尾换行。
    pub fn selected_text_for_copy(&self) -> String {
        let parts: Vec<String> = self
            .cursors
            .iter()
            .filter(|c| !c.is_empty())
            .map(|c| self.text[c.range()].to_string())
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
        // 完全空文档没有可复制的行内容
        if self.text.is_empty() {
            return String::new();
        }
        let all: Vec<&str> = self.text.split('\n').collect();
        let lines: Vec<&str> = self
            .unique_selected_lines()
            .iter()
            .filter_map(|line| all.get(*line).copied())
            .collect();
        format!("{}\n", lines.join("\n"))
    }

    /// 剪切与复制共用同一套剪贴板文本：全部折叠时删整行，有选区时只删非空区间。
    pub fn cut_selections(&mut self) -> String {
        let copied = self.selected_text_for_copy();
        if !self.has_any_selection() {
            self.delete_lines();
            self.status = String::from("剪切整行");
            return copied;
        }
        self.edit(|ed| {
            let norm = std::mem::take(&mut ed.cursors);
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(norm.len());
            let mut delta: isize = 0;

            for c in norm {
                let r = c.range();
                let s = (r.start as isize + delta) as usize;
                let e = (r.end as isize + delta) as usize;
                if s < e {
                    text.replace_range(s..e, "");
                    delta -= (e - s) as isize;
                }
                // 折叠光标不删除字符，只随前面的删除左移
                next.push(Cursor::new(s));
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = String::from("剪切");
        });
        copied
    }

    /// 全选全文。
    pub fn select_all(&mut self) {
        self.clear_transient_stacks(KeepStack::None);
        self.cursors = vec![Cursor {
            anchor: 0,
            head: self.text.len(),
        }];
        self.status = String::from("全选");
        self.refresh_selection_decorations();
    }

    // ---------- 行编辑操作（全部支持多光标） ----------

    /// 删除光标或选区覆盖的整行（支持多光标与列保持）。
    pub fn delete_lines(&mut self) {
        self.edit(|ed| {
            let orig = ed.text.clone();
            let primary_col = ed.position_of(ed.main_cursor().head).1;
            let target_lines = ed.unique_selected_lines();
            let mut lines: Vec<String> = orig.split('\n').map(str::to_string).collect();

            for &line_idx in target_lines.iter().rev() {
                if lines.len() <= 1 {
                    lines[0].clear();
                } else if line_idx < lines.len() {
                    lines.remove(line_idx);
                }
            }

            let new_text = lines.join("\n");
            let max_line = lines.len().saturating_sub(1);
            let mut removed_before = 0usize;
            let next_cursors: Vec<Cursor> = target_lines
                .into_iter()
                .map(|orig_line| {
                    let adj_line = orig_line.saturating_sub(removed_before).min(max_line);
                    removed_before += 1;
                    let start = line_start_in(&new_text, adj_line);
                    Cursor::new(col_to_byte_in(&new_text, start, primary_col))
                })
                .collect();

            ed.text = new_text;
            ed.cursors = next_cursors;
            ed.status = Action::DeleteLine.label().into();
        });
    }

    /// 复制当前行到下方（支持多光标，光标移动到新复制行的同列位置）。
    fn duplicate_lines(&mut self) {
        self.edit(|ed| {
            let orig = ed.text.clone();
            let old_cursors = std::mem::take(&mut ed.cursors);
            let lines = unique_lines_for(&orig, &old_cursors);
            let mut text = std::mem::take(&mut ed.text);
            let mut new_cursors = Vec::with_capacity(lines.len());
            let mut delta: isize = 0;

            for line in lines {
                let orig_start = line_start_in(&orig, line);
                let orig_lr = line_range_in(&orig, orig_start);
                let shifted_start = (orig_lr.start as isize + delta) as usize;
                let shifted_end = (orig_lr.end as isize + delta) as usize;

                let line_slice = text[shifted_start..shifted_end].to_string();
                let needs_prefix_nl = !line_slice.ends_with('\n');
                let insertion = if needs_prefix_nl {
                    format!("\n{line_slice}")
                } else {
                    line_slice
                };
                text.insert_str(shifted_end, &insertion);

                if let Some(c) = old_cursors
                    .iter()
                    .find(|c| c.head >= orig_lr.start && c.head <= orig_lr.end)
                {
                    let col = orig[orig_lr.start..c.head.min(orig_lr.end)].chars().count();
                    let inserted_base = shifted_end + usize::from(needs_prefix_nl);
                    let caret = col_to_byte_in(&text, inserted_base, col);
                    new_cursors.push(Cursor::new(caret));
                }

                delta += insertion.len() as isize;
            }

            ed.text = text;
            ed.cursors = if new_cursors.is_empty() {
                old_cursors
            } else {
                new_cursors
            };
            ed.status = Action::DuplicateLine.label().into();
        });
    }

    /// IDEA Split Line：在光标处插入换行与原行缩进，光标保留在原行末尾。
    fn split_lines(&mut self) {
        self.edit(|ed| {
            let norm = std::mem::take(&mut ed.cursors);
            let orig = ed.text.clone();
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(norm.len());
            let mut delta: isize = 0;

            for c in norm {
                let r = c.range();
                let indent = line_indent_in(&orig, r.start);
                let insertion = format!("\n{indent}");
                let start = (r.start as isize + delta) as usize;
                let end = (r.end as isize + delta) as usize;
                text.replace_range(start..end, &insertion);
                next.push(Cursor::new(start));
                delta += insertion.len() as isize - (r.end - r.start) as isize;
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = Action::SplitLine.label().into();
        });
    }

    /// 合并当前行与下一行，自动把下一行前导空白折叠为单个空格（支持多光标）。
    fn join_lines(&mut self) {
        self.edit(|ed| {
            let lines = unique_lines_for(&ed.text, &ed.cursors);
            let mut text = std::mem::take(&mut ed.text);
            let mut carets = Vec::with_capacity(lines.len());

            for line in lines.into_iter().rev() {
                let total_lines = text.bytes().filter(|&b| b == b'\n').count() + 1;
                let start1 = line_start_in(&text, line);
                let r1 = line_range_in(&text, start1);
                if line + 1 >= total_lines {
                    carets.push(line_content_end_in(&text, &r1));
                    continue;
                }
                let start2 = line_start_in(&text, line + 1);
                let r2 = line_range_in(&text, start2);

                let first_content = text[r1.clone()]
                    .trim_end_matches(['\n', '\r'])
                    .to_string();
                let second_raw = &text[r2.clone()];
                let has_trailing_nl = second_raw.ends_with('\n');
                let second_trimmed = second_raw.trim_matches([' ', '\t', '\n', '\r']);
                let sep = if !first_content.is_empty() && !second_trimmed.is_empty() {
                    " "
                } else {
                    ""
                };
                let joined = format!(
                    "{}{}{}{}",
                    first_content,
                    sep,
                    second_trimmed,
                    if has_trailing_nl { "\n" } else { "" }
                );
                let caret = r1.start + first_content.len();
                text.replace_range(r1.start..r2.end, &joined);
                carets.push(caret);
            }

            carets.reverse();
            let len = text.len();
            ed.text = text;
            ed.cursors = carets
                .into_iter()
                .map(|p| Cursor::new(p.min(len)))
                .collect();
            ed.status = Action::JoinLines.label().into();
        });
    }

    /// 在当前行下方插入带同等缩进的新行，并把光标移入新行缩进后（支持多光标）。
    fn insert_line_below(&mut self) {
        self.edit(|ed| {
            let orig = ed.text.clone();
            let lines = unique_lines_for(&orig, &ed.cursors);
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(lines.len());
            let mut delta: isize = 0;

            for line in lines {
                let orig_start = line_start_in(&orig, line);
                let orig_r = line_range_in(&orig, orig_start);
                let indent = line_indent_in(&orig, orig_r.start);
                let has_nl = orig[orig_r.clone()].ends_with('\n');
                let insertion = if has_nl {
                    format!("{indent}\n")
                } else {
                    format!("\n{indent}")
                };
                let insert_at = (orig_r.end as isize + delta) as usize;
                text.insert_str(insert_at, &insertion);

                let caret = if has_nl {
                    insert_at + indent.len()
                } else {
                    insert_at + 1 + indent.len()
                };
                next.push(Cursor::new(caret));
                delta += insertion.len() as isize;
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = Action::InsertLineBelow.label().into();
        });
    }

    /// 在当前行上方插入带同等缩进的新行，并把光标移入新行缩进后（支持多光标）。
    fn insert_line_above(&mut self) {
        self.edit(|ed| {
            let orig = ed.text.clone();
            let lines = unique_lines_for(&orig, &ed.cursors);
            let mut text = std::mem::take(&mut ed.text);
            let mut next = Vec::with_capacity(lines.len());
            let mut delta: isize = 0;

            for line in lines {
                let orig_start = line_start_in(&orig, line);
                let indent = line_indent_in(&orig, orig_start);
                let insertion = format!("{indent}\n");
                let insert_at = (orig_start as isize + delta) as usize;
                text.insert_str(insert_at, &insertion);
                next.push(Cursor::new(insert_at + indent.len()));
                delta += insertion.len() as isize;
            }

            ed.text = text;
            ed.cursors = next;
            ed.status = Action::InsertLineAbove.label().into();
        });
    }

    /// 向上或向下移动当前光标/选区覆盖的行块，并保持每个选区 anchor 与 head 在行内的字符列偏移。
    fn move_lines(&mut self, dir: i32) {
        self.edit(|ed| {
            let selected_lines = ed.unique_selected_lines();
            let mut lines: Vec<&str> = ed.text.split('\n').collect();
            if lines.len() <= 1 || selected_lines.is_empty() {
                ed.status = "没有相邻行可移动".into();
                return;
            }

            let start_line = selected_lines[0];
            let end_line = *selected_lines.last().unwrap();

            let line_delta: isize = if dir < 0 {
                if start_line == 0 {
                    ed.status = "已到第一行".into();
                    return;
                }
                let moving: Vec<&str> = lines.drain(start_line..=end_line).collect();
                lines.splice((start_line - 1)..(start_line - 1), moving);
                -1
            } else {
                if end_line + 1 >= lines.len() {
                    ed.status = "已到最后一行".into();
                    return;
                }
                let moving: Vec<&str> = lines.drain(start_line..=end_line).collect();
                lines.splice((start_line + 1)..(start_line + 1), moving);
                1
            };

            let old_positions: Vec<((usize, usize), (usize, usize))> = ed
                .cursors
                .iter()
                .map(|c| (ed.position_of(c.anchor), ed.position_of(c.head)))
                .collect();
            let new_text = lines.join("\n");
            let max_line = lines.len() - 1;

            let new_cursors = old_positions
                .into_iter()
                .map(|((a_line, a_col), (h_line, h_col))| {
                    let ta_line = ((a_line as isize + line_delta).clamp(0, max_line as isize)) as usize;
                    let th_line = ((h_line as isize + line_delta).clamp(0, max_line as isize)) as usize;
                    Cursor {
                        anchor: col_to_byte_in(&new_text, line_start_in(&new_text, ta_line), a_col),
                        head: col_to_byte_in(&new_text, line_start_in(&new_text, th_line), h_col),
                    }
                })
                .collect();

            ed.text = new_text;
            ed.cursors = new_cursors;
            ed.status = String::from(if dir < 0 {
                Action::MoveLineUp.label()
            } else {
                Action::MoveLineDown.label()
            });
        });
    }

    /// 切换行注释（对齐 `spec/src/documentOps.ts` `toggleLineComments` 算法）。
    fn toggle_line_comment(&mut self) {
        let Some(prefix) = self.ast.lang.comment_prefix() else {
            self.status = String::from("当前语言不支持行注释");
            return;
        };
        self.edit(|ed| {
            let orig = ed.text.clone();
            let old_cursors = std::mem::take(&mut ed.cursors);
            let target_lines = ed.unique_selected_lines_for(&orig, &old_cursors);
            let mut lines: Vec<String> = orig.split('\n').map(str::to_string).collect();

            let non_empty: Vec<usize> = target_lines
                .iter()
                .copied()
                .filter(|&idx| idx < lines.len() && !lines[idx].trim().is_empty())
                .collect();
            let check_lines = if non_empty.is_empty() {
                target_lines.clone()
            } else {
                non_empty
            };

            let marker_with_space = format!("{prefix} ");
            let all_commented = !check_lines.is_empty()
                && check_lines
                    .iter()
                    .all(|&idx| lines[idx].trim_start().starts_with(prefix));

            // 记录每行的 `(字符列阈值, 字符偏移增量)`。
            let mut adjustments: Vec<(usize, usize, isize)> = Vec::new();

            if all_commented {
                for &idx in &check_lines {
                    let line = &mut lines[idx];
                    let indent_bytes = line.len() - line.trim_start().len();
                    let indent_cols = line[..indent_bytes].chars().count();
                    let rest = &line[indent_bytes..];
                    let remove_bytes = if rest.starts_with(&marker_with_space) {
                        marker_with_space.len()
                    } else {
                        prefix.len()
                    };
                    let remove_cols = rest[..remove_bytes].chars().count();
                    line.replace_range(indent_bytes..(indent_bytes + remove_bytes), "");
                    adjustments.push((idx, indent_cols, -(remove_cols as isize)));
                }
            } else {
                let min_indent_cols = check_lines
                    .iter()
                    .filter_map(|&idx| {
                        let l = lines.get(idx)?;
                        let indent_bytes = l.len() - l.trim_start().len();
                        Some(l[..indent_bytes].chars().count())
                    })
                    .min()
                    .unwrap_or(0);
                let marker_cols = marker_with_space.chars().count();

                for &idx in &target_lines {
                    if idx >= lines.len() {
                        continue;
                    }
                    let line = &mut lines[idx];
                    let char_len = line.chars().count();
                    let pad = min_indent_cols.saturating_sub(char_len);
                    let insert_col = min_indent_cols.min(char_len);
                    let insert_byte = line
                        .char_indices()
                        .nth(insert_col)
                        .map(|(i, _)| i)
                        .unwrap_or(line.len());
                    let inserted = format!("{}{}", " ".repeat(pad), marker_with_space);
                    line.insert_str(insert_byte, &inserted);
                    adjustments.push((
                        idx,
                        min_indent_cols,
                        (pad + marker_cols) as isize,
                    ));
                }
            }

            let new_text = lines.join("\n");
            let adjust_offset = |offset: usize| -> usize {
                let off = offset.min(orig.len());
                let line = orig[..off].bytes().filter(|&b| b == b'\n').count();
                let start = line_start_in(&orig, line);
                let col = orig[start..off].chars().count();
                let next_col = if let Some(&(_, threshold, delta)) =
                    adjustments.iter().find(|&&(l, _, _)| l == line)
                {
                    if delta > 0 {
                        if col >= threshold {
                            col + delta as usize
                        } else {
                            col
                        }
                    } else if col > threshold {
                        threshold.max((col as isize + delta).max(0) as usize)
                    } else {
                        col
                    }
                } else {
                    col
                };
                col_to_byte_in(&new_text, line_start_in(&new_text, line), next_col)
            };

            ed.cursors = old_cursors
                .into_iter()
                .map(|c| Cursor {
                    anchor: adjust_offset(c.anchor),
                    head: adjust_offset(c.head),
                })
                .collect();
            ed.text = new_text;
            ed.status = String::from(if all_commented {
                "取消行注释"
            } else {
                "添加行注释"
            });
        });
    }

    /// AST 感知格式化当前源码。
    fn format_code(&mut self) {
        let Some(formatted) = self.ast.format_document(&self.text) else {
            self.status = String::from("当前模式不支持代码格式化");
            return;
        };
        if formatted == self.text {
            self.status = String::from("代码已是标准格式");
            return;
        }
        self.edit(|ed| {
            let old_positions: Vec<(usize, usize)> =
                ed.cursors.iter().map(|c| ed.position_of(c.head)).collect();
            let max_line = formatted.bytes().filter(|&b| b == b'\n').count();
            let next_cursors = old_positions
                .into_iter()
                .map(|(l, c)| {
                    let target_line = l.min(max_line);
                    let start = line_start_in(&formatted, target_line);
                    Cursor::new(col_to_byte_in(&formatted, start, c))
                })
                .collect();
            ed.text = formatted;
            ed.cursors = next_cursors;
            ed.status = String::from("已格式化代码");
        });
    }

    // ---------- IDEA 风格可逆多光标 ----------

    /// 向下或向上增/收列光标：首次以主光标所在行列为锚点；反向按键时先向锚点收缩，再向反方向展开。
    fn update_column_carets(&mut self, dir: i32) {
        self.clear_transient_stacks(KeepStack::Column);
        let total_lines = self.line_count();
        let primary = self.main_cursor();
        let (p_line, p_col) = self.position_of(primary.head);

        let mut anchor = self.column_caret_anchor.unwrap_or(ColumnCaretAnchor {
            anchor_line: p_line,
            head_line: p_line,
            column: p_col,
        });

        if dir > 0 {
            if anchor.head_line + 1 < total_lines {
                anchor.head_line += 1;
            }
        } else if anchor.head_line > 0 {
            anchor.head_line -= 1;
        }

        let lower = anchor.anchor_line.min(anchor.head_line);
        let upper = anchor.anchor_line.max(anchor.head_line);
        let mut next = Vec::with_capacity(upper - lower + 1);
        for line in lower..=upper {
            let start = self.line_start_index(line);
            next.push(Cursor::new(self.col_to_byte(start, anchor.column)));
        }

        self.column_caret_anchor = Some(anchor);
        self.cursors = next;
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("多光标 ({} 个)", self.cursors.len());
    }

    /// 逐个选中下一个相同匹配（`Ctrl+G`）：无选区时先选中当前词，有选区时向下追加匹配并入栈。
    fn select_next_occurrence(&mut self) {
        self.clear_transient_stacks(KeepStack::Occurrence);
        let prev = self.cursors.clone();
        let primary = self.main_cursor();

        // 1. 单折叠光标首次触发时先选中所在单词。
        if prev.len() == 1 && primary.is_empty() {
            if let Some(word) = word_range_at(&self.text, primary.head) {
                self.occurrence_history.push(prev);
                self.cursors = vec![Cursor {
                    anchor: word.start,
                    head: word.end,
                }];
                self.refresh_selection_decorations();
                self.needs_scroll_to_caret = true;
                self.status = format!("选中单词 \"{}\"", &self.text[word]);
            }
            return;
        }

        // 2. 取首个非空选区作为检索关键字。
        let Some(seed) = prev.iter().find(|c| !c.is_empty()) else {
            return;
        };
        let needle = &self.text[seed.range()];
        if needle.is_empty() {
            return;
        }
        let matches = search_ranges(&self.text, needle);
        if matches.is_empty() {
            return;
        }

        let last_end = prev.last().map(|c| c.range().end).unwrap_or(0);
        let candidate = matches
            .iter()
            .filter(|m| m.start >= last_end)
            .chain(matches.iter().filter(|m| m.start < last_end))
            .find(|m| !prev.iter().any(|c| c.range() == **m))
            .cloned();

        let Some(next_match) = candidate else {
            self.status = String::from("已选中全部匹配");
            return;
        };

        self.occurrence_history.push(prev.clone());
        let mut next = prev;
        next.push(Cursor {
            anchor: next_match.start,
            head: next_match.end,
        });
        self.cursors = next;
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("多光标匹配 ({} 个)", self.cursors.len());
    }

    /// 回退上一个匹配选中（`Ctrl+Shift+G`）。
    fn unselect_occurrence(&mut self) {
        self.clear_transient_stacks(KeepStack::Occurrence);
        if let Some(prev) = self.occurrence_history.pop() {
            self.cursors = prev;
            self.normalize_cursors();
            self.refresh_selection_decorations();
            self.needs_scroll_to_caret = true;
            self.status = format!("回退匹配 ({} 个)", self.cursors.len());
        } else if self.cursors.len() > 1 {
            self.cursors.pop();
            self.normalize_cursors();
            self.refresh_selection_decorations();
            self.needs_scroll_to_caret = true;
            self.status = format!("回退匹配 ({} 个)", self.cursors.len());
        } else {
            let head = self.main_cursor().head;
            if !self.main_cursor().is_empty() {
                self.cursors = vec![Cursor::new(head)];
                self.refresh_selection_decorations();
                self.status = String::from("已取消匹配选区");
            }
        }
    }

    /// 选中全篇所有相同匹配（`Ctrl+Cmd+G`）。
    fn select_all_occurrences(&mut self) {
        self.clear_transient_stacks(KeepStack::None);
        let primary = self.main_cursor();
        let needle_range = if !primary.is_empty() {
            Some(primary.range())
        } else {
            word_range_at(&self.text, primary.head)
        };
        let Some(r) = needle_range else {
            return;
        };
        let needle = &self.text[r];
        if needle.is_empty() {
            return;
        }
        let matches = search_ranges(&self.text, needle);
        if matches.is_empty() {
            return;
        }
        self.cursors = matches
            .into_iter()
            .map(|m| Cursor {
                anchor: m.start,
                head: m.end,
            })
            .collect();
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("已选中全部 {} 处匹配", self.cursors.len());
    }

    /// 总取消命令（`Esc`）：优先关闭激活浮层上下文；无浮层时折叠选区或多光标回主光标。
    pub fn collapse_or_close_overlay(&mut self) -> bool {
        if self.active_overlay != ActiveOverlay::None {
            self.close_active_overlay();
            return true;
        }
        let has_selection = self.cursors.iter().any(|c| !c.is_empty());
        if !has_selection && self.cursors.len() <= 1 {
            return false;
        }
        self.clear_transient_stacks(KeepStack::None);
        let pos = self.main_cursor().head;
        self.cursors = vec![Cursor::new(pos)];
        self.refresh_selection_decorations();
        self.status = Action::CollapseToSingleCursor.label().into();
        true
    }

    pub fn close_active_overlay(&mut self) {
        match self.active_overlay {
            ActiveOverlay::Find | ActiveOverlay::Replace => self.close_search(),
            ActiveOverlay::GotoLine => self.close_goto_line(),
            ActiveOverlay::Outline => self.close_outline(),
            ActiveOverlay::None => {}
        }
    }

    // ---------- AST 选区扩缩（带精确历史栈） ----------

    fn expand_selection(&mut self) {
        self.clear_transient_stacks(KeepStack::Selection);
        let current = self.main_cursor();
        let cur_range = current.range();
        let expanded = self.ast.expanded_range(&self.text, cur_range.clone());
        if expanded != cur_range {
            self.selection_history.push(current);
            let next = if current.head < current.anchor {
                Cursor {
                    anchor: expanded.end,
                    head: expanded.start,
                }
            } else {
                Cursor {
                    anchor: expanded.start,
                    head: expanded.end,
                }
            };
            self.cursors = vec![next];
            self.refresh_selection_decorations();
            self.needs_scroll_to_caret = true;
            let prefix = if self.capabilities().ast {
                "AST 扩大选区"
            } else {
                "扩大选区"
            };
            self.status = format!("{prefix} ({})", self.ast_node_type);
        } else {
            self.status = String::from("已扩选到最大范围");
        }
    }

    fn shrink_selection(&mut self) {
        self.clear_transient_stacks(KeepStack::Selection);
        if let Some(prev) = self.selection_history.pop() {
            self.cursors = vec![prev];
            self.refresh_selection_decorations();
            self.needs_scroll_to_caret = true;
            self.status = format!("缩小选区 ({})", self.ast_node_type);
        } else {
            self.status = String::from("已缩回初始选区");
        }
    }

    // ---------- 感知语义的括号跳转与历史回溯栈 ----------

    fn jump_to_enclosing_open_bracket(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::Bracket);
        let primary = self.main_cursor();
        if let Some(pos) = self.ast.enclosing_open_bracket(&self.text, primary.head) {
            if pos != primary.head {
                self.bracket_history.push(primary);
            }
            let next = if extend {
                Cursor {
                    anchor: primary.anchor,
                    head: pos,
                }
            } else {
                Cursor::new(pos)
            };
            self.cursors = vec![next];
            self.refresh_selection_decorations();
            self.needs_scroll_to_caret = true;
            self.status = Action::JumpToEnclosingOpenBracket.label().into();
        } else {
            self.status = String::from("外层没有未闭合左括号");
        }
    }

    fn jump_to_inner_bracket(&mut self) {
        self.clear_transient_stacks(KeepStack::Bracket);
        if let Some(prev) = self.bracket_history.pop() {
            self.cursors = vec![prev];
            self.refresh_selection_decorations();
            self.needs_scroll_to_caret = true;
            self.status = Action::JumpToInnerBracket.label().into();
        } else {
            self.status = String::from("已回到最内层位置");
        }
    }

    fn jump_to_matching_bracket(&mut self, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let primary = self.main_cursor();
        if let Some(info) = self.ast.matching_bracket(&self.text, primary.head) {
            let next = if extend {
                Cursor {
                    anchor: primary.anchor,
                    head: info.target,
                }
            } else {
                Cursor::new(info.target)
            };
            self.cursors = vec![next];
            self.refresh_selection_decorations();
            self.needs_scroll_to_caret = true;
            self.status = Action::JumpToMatchingBracket.label().into();
        } else {
            self.status = String::from("光标附近没有配对括号");
        }
    }

    // ---------- Goto Line 与 Outline 大纲导航 ----------

    /// 打开跳转到指定行输入条并预填当前 `行:列`。
    pub fn open_goto_line(&mut self) {
        self.find.visible = false;
        self.outline.open = false;
        let (row, col) = self.position_of(self.main_cursor().head);
        self.goto_line.visible = true;
        self.goto_line.input = format!("{}:{}", row + 1, col + 1);
        self.active_overlay = ActiveOverlay::GotoLine;
        self.status = String::from("跳转到指定行");
    }

    pub fn close_goto_line(&mut self) {
        self.goto_line.visible = false;
        if self.active_overlay == ActiveOverlay::GotoLine {
            self.active_overlay = ActiveOverlay::None;
        }
    }

    /// 跳转到 1-based 行（以及可选 1-based 列）；未指定列时停在该行首个非空白字符。
    pub fn jump_to_line_col(&mut self, line_1based: usize, col_1based: Option<usize>) {
        self.clear_transient_stacks(KeepStack::None);
        let max_line = self.line_count().saturating_sub(1);
        let target_line = line_1based.saturating_sub(1).min(max_line);
        let line_start = self.line_start_index(target_line);
        let offset = match col_1based {
            Some(c) => self.col_to_byte(line_start, c.saturating_sub(1)),
            None => {
                let r = self.line_range(line_start);
                let content = self.text[r.clone()].trim_end_matches(['\n', '\r']);
                let indent = content
                    .char_indices()
                    .find(|&(_, ch)| ch != ' ' && ch != '\t')
                    .map(|(i, _)| i)
                    .unwrap_or(content.len());
                r.start + indent
            }
        };
        self.cursors = vec![Cursor::new(offset)];
        self.close_goto_line();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("跳转到第 {} 行", target_line + 1);
    }

    /// 切换文件大纲浮层。
    pub fn toggle_outline(&mut self) {
        if !self.capabilities().outline {
            self.status = String::from("当前模式无结构大纲");
            return;
        }
        self.find.visible = false;
        self.goto_line.visible = false;
        let next_open = !self.outline.open;
        self.outline.open = next_open;
        if next_open {
            self.outline.filter.clear();
            self.outline.active_index =
                compute_active_outline_index(&self.outline.items, self.main_cursor().head);
            self.outline.selected_index = self.outline.active_index.unwrap_or(0);
            self.active_overlay = ActiveOverlay::Outline;
            self.status = format!("大纲 ({} 项)", self.outline.items.len());
        } else {
            self.active_overlay = ActiveOverlay::None;
        }
    }

    pub fn close_outline(&mut self) {
        self.outline.open = false;
        if self.active_overlay == ActiveOverlay::Outline {
            self.active_overlay = ActiveOverlay::None;
        }
    }

    /// 根据索引跳转到大纲条目的源码位置。
    pub fn select_outline_item(&mut self, item_index: usize) {
        let Some(item) = self.outline.items.get(item_index).cloned() else {
            return;
        };
        self.clear_transient_stacks(KeepStack::None);
        self.cursors = vec![Cursor::new(item.offset.min(self.text.len()))];
        self.close_outline();
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("跳转到 {} (L{})", item.name, item.line);
    }

    fn prev_outline_item(&mut self, extend: bool) {
        if !self.capabilities().outline {
            return;
        }
        let primary = self.main_cursor();
        let Some(target) = self
            .outline
            .items
            .iter()
            .rev()
            .find(|item| item.offset < primary.head)
            .cloned()
        else {
            self.status = String::from("已到第一条大纲项");
            return;
        };
        self.clear_transient_stacks(KeepStack::None);
        let next = if extend {
            Cursor {
                anchor: primary.anchor,
                head: target.offset,
            }
        } else {
            Cursor::new(target.offset)
        };
        self.cursors = vec![next];
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("上一个字段: {} (L{})", target.name, target.line);
    }

    fn next_outline_item(&mut self, extend: bool) {
        if !self.capabilities().outline {
            return;
        }
        let primary = self.main_cursor();
        let Some(target) = self
            .outline
            .items
            .iter()
            .find(|item| item.offset > primary.head)
            .cloned()
        else {
            self.status = String::from("已到最后一条大纲项");
            return;
        };
        self.clear_transient_stacks(KeepStack::None);
        let next = if extend {
            Cursor {
                anchor: primary.anchor,
                head: target.offset,
            }
        } else {
            Cursor::new(target.offset)
        };
        self.cursors = vec![next];
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("下一个字段: {} (L{})", target.name, target.line);
    }

    // ---------- 查找与替换 ----------

    /// 打开查找或替换栏：若主光标有单行非空选区，自动填入搜索框。
    pub fn open_search(&mut self, replace_mode: bool) {
        self.goto_line.visible = false;
        self.outline.open = false;
        self.find.visible = true;
        self.find.replace_mode = replace_mode;
        self.active_overlay = if replace_mode {
            ActiveOverlay::Replace
        } else {
            ActiveOverlay::Find
        };
        let main = self.main_cursor();
        if !main.is_empty() {
            let selected = &self.text[main.range()];
            if !selected.contains('\n') {
                self.find.query = selected.to_string();
            }
        }
        self.recompute_find_matches();
        self.find.active_index = if self.find.matches.is_empty() {
            None
        } else {
            Some(0)
        };
        self.status = String::from(if replace_mode { "替换" } else { "查找" });
    }

    /// 关闭查找栏并清理高亮。
    pub fn close_search(&mut self) {
        self.find.visible = false;
        self.find.matches.clear();
        self.find.active_index = None;
        if matches!(
            self.active_overlay,
            ActiveOverlay::Find | ActiveOverlay::Replace
        ) {
            self.active_overlay = ActiveOverlay::None;
        }
    }

    /// 搜索词或搜索选项变动时重算匹配列表并自动跳转到第一个命中。
    pub fn on_find_query_changed(&mut self) {
        self.recompute_find_matches();
        if self.find.matches.is_empty() {
            self.find.active_index = None;
            self.status = String::from("无匹配");
        } else {
            self.find.active_index = Some(0);
            self.jump_to_match(0);
        }
    }

    pub fn recompute_find_matches(&mut self) {
        if !self.find.visible || self.find.query.is_empty() {
            self.find.matches.clear();
            self.find.active_index = None;
            return;
        }
        self.find.matches = search_ranges_with_options(
            &self.text,
            &self.find.query,
            self.find.case_sensitive,
            self.find.whole_word,
        );
    }

    pub fn find_next(&mut self) {
        if self.find.matches.is_empty() {
            self.status = String::from("无匹配");
            return;
        }
        let next = self
            .find
            .active_index
            .map(|i| (i + 1) % self.find.matches.len())
            .unwrap_or(0);
        self.find.active_index = Some(next);
        self.jump_to_match(next);
    }

    pub fn find_prev(&mut self) {
        if self.find.matches.is_empty() {
            self.status = String::from("无匹配");
            return;
        }
        let len = self.find.matches.len();
        let prev = self
            .find
            .active_index
            .map(|i| (i + len - 1) % len)
            .unwrap_or(0);
        self.find.active_index = Some(prev);
        self.jump_to_match(prev);
    }

    fn jump_to_match(&mut self, index: usize) {
        let Some(r) = self.find.matches.get(index).cloned() else {
            return;
        };
        self.clear_transient_stacks(KeepStack::None);
        self.cursors = vec![Cursor {
            anchor: r.start,
            head: r.end,
        }];
        self.refresh_selection_decorations();
        self.needs_scroll_to_caret = true;
        self.status = format!("匹配 {} / {}", index + 1, self.find.matches.len());
    }

    pub fn replace_current(&mut self) {
        let Some(idx) = self.find.active_index else {
            return;
        };
        let Some(target) = self.find.matches.get(idx).cloned() else {
            return;
        };
        let rep = self.find.replacement.clone();
        self.edit(|ed| {
            ed.text.replace_range(target.clone(), &rep);
            ed.cursors = vec![Cursor::new(target.start + rep.len())];
            ed.status = String::from("已替换 1 处");
        });
        if self.find.matches.is_empty() {
            self.find.active_index = None;
        } else {
            let next_idx = idx.min(self.find.matches.len() - 1);
            self.find.active_index = Some(next_idx);
            self.jump_to_match(next_idx);
        }
    }

    pub fn replace_all(&mut self) {
        if self.find.query.is_empty() || self.find.matches.is_empty() {
            return;
        }
        let matches = self.find.matches.clone();
        let count = matches.len();
        let rep = self.find.replacement.clone();
        self.edit(|ed| {
            let mut text = std::mem::take(&mut ed.text);
            for r in matches.into_iter().rev() {
                text.replace_range(r, &rep);
            }
            ed.text = text;
            ed.cursors = vec![Cursor::new(0)];
            ed.status = format!("已全部替换 {count} 处");
        });
        self.find.active_index = None;
    }

    // ---------- 鼠标定位与语言切换 ----------

    /// 鼠标点击或拖拽定位主光标（精确字节偏移）。
    pub fn click_offset(&mut self, offset: usize, extend: bool) {
        self.clear_transient_stacks(KeepStack::None);
        let at = clamp_to_char_boundary(&self.text, offset.min(self.text.len()));
        let mut c = self.main_cursor();
        update_cursor_pos(&mut c, at, extend);
        self.cursors = vec![c];
        self.refresh_selection_decorations();
        let (line, col) = self.position_of(at);
        self.status = format!("Ln {}, Col {}", line + 1, col + 1);
    }

    /// `Alt+Click` 在指定偏移处添加或移除额外光标。
    pub fn toggle_cursor_at(&mut self, offset: usize) {
        self.clear_transient_stacks(KeepStack::None);
        let at = clamp_to_char_boundary(&self.text, offset.min(self.text.len()));
        if self.cursors.len() > 1
            && let Some(pos) = self.cursors.iter().position(|c| c.head == at)
        {
            self.cursors.remove(pos);
        } else {
            self.cursors.push(Cursor::new(at));
        }
        self.normalize_cursors();
        self.refresh_selection_decorations();
        self.status = format!("多光标 ({} 个)", self.cursors.len());
    }

    /// 双击选中光标所在单词。
    pub fn select_word_at_offset(&mut self, offset: usize) {
        self.clear_transient_stacks(KeepStack::None);
        if let Some(r) = word_range_at(&self.text, offset) {
            self.cursors = vec![Cursor {
                anchor: r.start,
                head: r.end,
            }];
            self.refresh_selection_decorations();
            self.status = format!("选中单词 \"{}\"", &self.text[r]);
        } else {
            self.click_offset(offset, false);
        }
    }

    /// 切换编程语言：若当前仍是内置示例则同步切换该语言示例，否则保留代码仅重析语法。
    pub fn switch_language(&mut self, next_lang: Lang) {
        self.ast.set_lang(next_lang);
        if sample::is_builtin_sample(&self.text) {
            self.text = String::from(sample::sample_for(next_lang));
            self.cursors = vec![Cursor::new(0)];
            self.undo.clear();
            self.redo.clear();
        }
        self.clear_transient_stacks(KeepStack::None);
        self.close_active_overlay();
        self.refresh_after_text_change();
        self.needs_scroll_to_caret = true;
        self.status = format!("切换到 {}", next_lang.label());
    }

    /// 重置为当前语言的默认演示代码。
    pub fn reset_sample(&mut self) {
        let lang = self.ast.lang;
        self.text = String::from(sample::sample_for(lang));
        self.cursors = vec![Cursor::new(0)];
        self.clear_transient_stacks(KeepStack::None);
        self.close_active_overlay();
        self.undo.clear();
        self.redo.clear();
        self.refresh_after_text_change();
        self.needs_scroll_to_caret = true;
        self.status = String::from("已重置示例");
    }

    // ---------- 命令分发（含语言能力裁剪） ----------

    /// 执行一条 IDEA 编辑器命令；`extend` 为 true 时保留固定端扩展选区。
    pub fn apply(&mut self, action: Action, extend: bool) {
        if !action.is_enabled(self.capabilities()) {
            self.status = format!("当前模式不支持「{}」", action.label());
            return;
        }
        match action {
            Action::CollapseToSingleCursor => {
                self.collapse_or_close_overlay();
            }
            Action::MoveToLineStart => self.move_line_start(extend),
            Action::MoveToLineEnd => self.move_line_end(extend),
            Action::MoveToFileStart => self.move_file_start(extend),
            Action::MoveToFileEnd => self.move_file_end(extend),
            Action::MoveWordLeft => self.move_word_left(extend),
            Action::MoveWordRight => self.move_word_right(extend),
            Action::GotoLine => self.open_goto_line(),
            Action::DeleteLine => self.delete_lines(),
            Action::DuplicateLine => self.duplicate_lines(),
            Action::SplitLine => self.split_lines(),
            Action::JoinLines => self.join_lines(),
            Action::InsertLineBelow => self.insert_line_below(),
            Action::InsertLineAbove => self.insert_line_above(),
            Action::MoveLineUp => self.move_lines(-1),
            Action::MoveLineDown => self.move_lines(1),
            Action::ToggleLineComment => self.toggle_line_comment(),
            Action::FormatCode => self.format_code(),
            Action::CloneCaretBelow => self.update_column_carets(1),
            Action::CloneCaretAbove => self.update_column_carets(-1),
            Action::SelectNextOccurrence => self.select_next_occurrence(),
            Action::UnselectOccurrence => self.unselect_occurrence(),
            Action::SelectAllOccurrences => self.select_all_occurrences(),
            Action::ExpandSelection => self.expand_selection(),
            Action::ShrinkSelection => self.shrink_selection(),
            Action::JumpToEnclosingOpenBracket => self.jump_to_enclosing_open_bracket(extend),
            Action::JumpToInnerBracket => self.jump_to_inner_bracket(),
            Action::JumpToMatchingBracket => self.jump_to_matching_bracket(extend),
            Action::ShowOutline => self.toggle_outline(),
            Action::PrevOutlineItem => self.prev_outline_item(extend),
            Action::NextOutlineItem => self.next_outline_item(extend),
            Action::OpenFind => self.open_search(false),
            Action::OpenReplace => self.open_search(true),
        }
    }
}

// ---------- 纯函数工具 ----------

/// 解析 `"18"` 或 `"18:5"` 格式的行/列输入（1-based）。
pub fn parse_line_col_input(raw: &str) -> Option<(usize, Option<usize>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((l_str, c_str)) = trimmed.split_once(':') {
        let line: usize = l_str.trim().parse().ok()?;
        let col: usize = c_str.trim().parse().ok()?;
        Some((line.max(1), Some(col.max(1))))
    } else {
        let line: usize = trimmed.parse().ok()?;
        Some((line.max(1), None))
    }
}

fn compute_active_outline_index(items: &[OutlineItem], offset: usize) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let mut active = None;
    for (i, item) in items.iter().enumerate() {
        if item.offset <= offset {
            active = Some(i);
        } else {
            break;
        }
    }
    active
}

fn step_word_left(text: &str, offset: usize) -> usize {
    let mut pos = offset.min(text.len());
    while pos > 0 {
        let prev = prev_char_boundary(text, pos);
        let ch = text[prev..pos].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            pos = prev;
        } else {
            break;
        }
    }
    if pos > 0 {
        let prev = prev_char_boundary(text, pos);
        let first_class = char_class(text[prev..pos].chars().next().unwrap_or(' '));
        while pos > 0 {
            let p = prev_char_boundary(text, pos);
            let ch = text[p..pos].chars().next().unwrap_or(' ');
            if char_class(ch) == first_class {
                pos = p;
            } else {
                break;
            }
        }
    }
    pos
}

fn step_word_right(text: &str, offset: usize) -> usize {
    let len = text.len();
    let mut pos = offset.min(len);
    while pos < len {
        let nxt = next_char_boundary(text, pos);
        let ch = text[pos..nxt].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            pos = nxt;
        } else {
            break;
        }
    }
    if pos < len {
        let nxt = next_char_boundary(text, pos);
        let first_class = char_class(text[pos..nxt].chars().next().unwrap_or(' '));
        while pos < len {
            let n = next_char_boundary(text, pos);
            let ch = text[pos..n].chars().next().unwrap_or(' ');
            if char_class(ch) == first_class {
                pos = n;
            } else {
                break;
            }
        }
    }
    pos
}

fn update_cursor_pos(c: &mut Cursor, at: usize, extend: bool) {
    if extend {
        c.head = at;
    } else {
        c.anchor = at;
        c.head = at;
    }
}

fn clamp_to_char_boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn char_class(ch: char) -> u8 {
    if is_word_char(ch) {
        1
    } else if ch.is_whitespace() {
        0
    } else {
        2
    }
}

fn line_range_in(text: &str, offset: usize) -> Range<usize> {
    let off = offset.min(text.len());
    let start = text[..off].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[off..]
        .find('\n')
        .map(|i| off + i + 1)
        .unwrap_or(text.len());
    start..end
}

fn line_start_in(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    let mut n = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            n += 1;
            if n == line {
                return i + 1;
            }
        }
    }
    text.len()
}

fn line_indent_in(text: &str, offset: usize) -> String {
    let r = line_range_in(text, offset);
    text[r]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

pub(crate) fn line_content_end_in(text: &str, r: &std::ops::Range<usize>) -> usize {
    r.start + text[r.start..r.end].trim_end_matches(['\n', '\r']).len()
}

fn col_to_byte_in(text: &str, line_start: usize, col: usize) -> usize {
    let r = line_range_in(text, line_start);
    let visible_end = line_content_end_in(text, &r);
    text[r.start..visible_end]
        .char_indices()
        .nth(col)
        .map(|(i, _)| r.start + i)
        .unwrap_or(visible_end)
}

fn unique_lines_for(text: &str, cursors: &[Cursor]) -> Vec<usize> {
    let mut set = BTreeSet::new();
    for c in cursors {
        let off = c.head.min(text.len());
        let line = text[..off].bytes().filter(|&b| b == b'\n').count();
        set.insert(line);
    }
    set.into_iter().collect()
}

/// 全文精确子串搜索，返回所有命中字节区间。
pub fn search_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    search_ranges_with_options(text, query, true, false)
}

/// 支持大小写敏感与全词匹配的全文搜索。
pub fn search_ranges_with_options(
    text: &str,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut results = Vec::new();
    if case_sensitive {
        let mut start = 0;
        while let Some(i) = text[start..].find(query) {
            let s = start + i;
            let e = s + query.len();
            if !whole_word || is_whole_word_boundary(text, s, e) {
                results.push(s..e);
            }
            start = s + query.len().max(1);
        }
    } else {
        // 按 char 逐位比较大小写折叠，保证非 ASCII 字节偏移完全精准。
        let q_lower: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        if q_lower.is_empty() {
            return results;
        }
        let char_offsets: Vec<(usize, char)> = text.char_indices().collect();
        let mut idx = 0usize;
        while idx < char_offsets.len() {
            let mut matched = true;
            let mut cur_char_idx = idx;
            let mut q_pos = 0usize;
            while q_pos < q_lower.len() {
                if cur_char_idx >= char_offsets.len() {
                    matched = false;
                    break;
                }
                let ch = char_offsets[cur_char_idx].1;
                let mut lower_iter = ch.to_lowercase();
                let mut ok = true;
                for lc in &mut lower_iter {
                    if q_pos >= q_lower.len() || lc != q_lower[q_pos] {
                        ok = false;
                        break;
                    }
                    q_pos += 1;
                }
                if !ok {
                    matched = false;
                    break;
                }
                cur_char_idx += 1;
            }
            if matched && q_pos == q_lower.len() {
                let s = char_offsets[idx].0;
                let e = char_offsets
                    .get(cur_char_idx)
                    .map(|&(b, _)| b)
                    .unwrap_or(text.len());
                if !whole_word || is_whole_word_boundary(text, s, e) {
                    results.push(s..e);
                    idx = cur_char_idx.max(idx + 1);
                    continue;
                }
            }
            idx += 1;
        }
    }
    results
}

fn is_whole_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let before_word = if start > 0 {
        let p = prev_char_boundary(text, start);
        text[p..start].chars().next().is_some_and(is_word_char)
    } else {
        false
    };
    let after_word = if end < text.len() {
        text[end..].chars().next().is_some_and(is_word_char)
    } else {
        false
    };
    !before_word && !after_word
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversible_column_carets_expand_and_shrink() {
        let mut ed = Editor::default();
        ed.text = String::from("line0\nline1\nline2\nline3\nline4");
        let start = ed.line_start_index(2) + 2;
        ed.cursors = vec![Cursor::new(start)];

        ed.apply(Action::CloneCaretBelow, false);
        assert_eq!(ed.cursors.len(), 2);
        ed.apply(Action::CloneCaretBelow, false);
        assert_eq!(ed.cursors.len(), 3);

        ed.apply(Action::CloneCaretAbove, false);
        assert_eq!(ed.cursors.len(), 2);
        ed.apply(Action::CloneCaretAbove, false);
        assert_eq!(ed.cursors.len(), 1);
        assert_eq!(ed.main_cursor().head, start);

        ed.apply(Action::CloneCaretAbove, false);
        assert_eq!(ed.cursors.len(), 2);
        assert_eq!(ed.position_of(ed.cursors[0].head), (1, 2));
        assert_eq!(ed.position_of(ed.cursors[1].head), (2, 2));
    }

    #[test]
    fn multi_cursor_edit_and_navigation() {
        let mut ed = Editor::default();
        ed.text = String::from("    foo\n    bar\n    baz");
        ed.cursors = vec![Cursor::new(2), Cursor::new(10), Cursor::new(18)];
        ed.apply(Action::MoveToLineStart, false);
        assert_eq!(
            ed.cursors
                .iter()
                .map(|c| ed.position_of(c.head))
                .collect::<Vec<_>>(),
            vec![(0, 4), (1, 4), (2, 4)]
        );
        ed.apply(Action::MoveToLineStart, false);
        assert_eq!(
            ed.cursors
                .iter()
                .map(|c| ed.position_of(c.head))
                .collect::<Vec<_>>(),
            vec![(0, 0), (1, 0), (2, 0)]
        );
        ed.insert_text("// ");
        assert_eq!(ed.text, "//     foo\n//     bar\n//     baz");
        assert_eq!(ed.cursors.len(), 3);
    }

    #[test]
    fn ast_expand_and_shrink_uses_exact_history_stack() {
        let mut ed = Editor::default();
        ed.text = String::from("fn f() { let x = foo(1, 2); }");
        ed.refresh_after_text_change();
        let pos = ed.text.find("foo").unwrap() + 1;
        ed.cursors = vec![Cursor::new(pos)];

        ed.apply(Action::ExpandSelection, false);
        let first = ed.main_range();
        assert_eq!(&ed.text[first.clone()], "foo");

        ed.apply(Action::ExpandSelection, false);
        let second = ed.main_range();
        assert!(second.start <= first.start && second.end >= first.end);

        ed.apply(Action::ShrinkSelection, false);
        assert_eq!(ed.main_range(), first);
        ed.apply(Action::ShrinkSelection, false);
        assert_eq!(ed.main_cursor(), Cursor::new(pos));
    }

    #[test]
    fn swap_lines_handles_no_trailing_newline() {
        let mut ed = Editor::default();
        ed.text = String::from("AAAA\nBBBB");
        ed.cursors = vec![Cursor::new(2)];
        ed.apply(Action::MoveLineDown, false);
        assert_eq!(ed.text, "BBBB\nAAAA");
        assert_eq!(ed.main_cursor().head, 7);
    }

    #[test]
    fn insert_line_below_does_not_add_extra_blank_line() {
        let mut ed = Editor::default();
        ed.text = String::from("    let a = 1;\n    let b = 2;\n");
        ed.cursors = vec![Cursor::new(6)];
        ed.apply(Action::InsertLineBelow, false);
        assert_eq!(ed.text, "    let a = 1;\n    \n    let b = 2;\n");
        assert_eq!(ed.position_of(ed.main_cursor().head), (1, 4));
    }

    #[test]
    fn split_line_keeps_cursor_at_original_line_end() {
        let mut ed = Editor::default();
        ed.text = String::from("    let a = 1;");
        let pos = ed.text.find("= ").unwrap();
        ed.cursors = vec![Cursor::new(pos)];
        ed.apply(Action::SplitLine, false);
        assert_eq!(ed.text, "    let a \n    = 1;");
        assert_eq!(ed.main_cursor().head, pos);
    }

    #[test]
    fn occurrence_highlight_requires_at_least_two_matches() {
        let mut ed = Editor::default();
        ed.text = String::from("let alpha = beta + alpha;");
        ed.cursors = vec![Cursor::new(4)];
        ed.refresh_after_text_change();
        assert_eq!(ed.occurrence_ranges.len(), 2);

        ed.cursors = vec![Cursor::new(12)];
        ed.refresh_selection_decorations();
        assert!(ed.occurrence_ranges.is_empty());
    }

    #[test]
    fn select_next_unselect_and_all_occurrences_work_with_history() {
        let mut ed = Editor::default();
        ed.text = String::from("foo + foo + bar + foo");
        ed.cursors = vec![Cursor::new(1)]; // inside first foo
        ed.apply(Action::SelectNextOccurrence, false);
        assert_eq!(ed.cursors.len(), 1);
        assert_eq!(&ed.text[ed.main_range()], "foo");

        ed.apply(Action::SelectNextOccurrence, false);
        assert_eq!(ed.cursors.len(), 2);

        ed.apply(Action::UnselectOccurrence, false);
        assert_eq!(ed.cursors.len(), 1);
        assert_eq!(&ed.text[ed.main_range()], "foo");

        ed.apply(Action::SelectAllOccurrences, false);
        assert_eq!(ed.cursors.len(), 3);
    }

    #[test]
    fn bracket_history_and_shift_extend_match_spec() {
        let mut ed = Editor::default();
        ed.text = String::from("fn f() { foo(bar); }");
        ed.refresh_after_text_change();
        let at_bar = ed.text.find("bar").unwrap() + 1;
        ed.cursors = vec![Cursor::new(at_bar)];

        // 跳向外层左括号 '('，再跳外层 '{'，然后内收退回
        ed.apply(Action::JumpToEnclosingOpenBracket, false);
        assert_eq!(&ed.text[ed.main_cursor().head..ed.main_cursor().head + 1], "(");
        ed.apply(Action::JumpToEnclosingOpenBracket, false);
        assert_eq!(&ed.text[ed.main_cursor().head..ed.main_cursor().head + 1], "{");

        ed.apply(Action::JumpToInnerBracket, false);
        assert_eq!(&ed.text[ed.main_cursor().head..ed.main_cursor().head + 1], "(");
        ed.apply(Action::JumpToInnerBracket, false);
        assert_eq!(ed.main_cursor().head, at_bar);

        // Shift+Cmd+] 选中至配对括号
        let open_paren = ed.text.find("foo(").unwrap() + 3;
        ed.cursors = vec![Cursor::new(open_paren)];
        ed.apply(Action::JumpToMatchingBracket, true);
        assert_eq!(&ed.text[ed.main_range()], "(bar");
    }

    #[test]
    fn toggle_line_comment_respects_language_and_plain_text_disables_it() {
        let mut ed = Editor::default();
        ed.ast.set_lang(Lang::Python);
        ed.text = String::from("    x = 1\n    y = 2");
        ed.cursors = vec![Cursor {
            anchor: 4,
            head: ed.text.len(),
        }];
        ed.apply(Action::ToggleLineComment, false);
        assert_eq!(ed.text, "    # x = 1\n    # y = 2");
        ed.apply(Action::ToggleLineComment, false);
        assert_eq!(ed.text, "    x = 1\n    y = 2");

        // PlainText 模式下自动禁用行注释
        ed.switch_language(Lang::PlainText);
        ed.text = String::from("hello");
        ed.cursors = vec![Cursor::new(0)];
        ed.apply(Action::ToggleLineComment, false);
        assert_eq!(ed.text, "hello");
    }

    #[test]
    fn search_options_case_insensitive_and_whole_word() {
        let text = "Foo foo foobar FOO";
        let exact = search_ranges_with_options(text, "foo", true, false);
        assert_eq!(exact.len(), 2); // foo, foo(bar)

        let ci = search_ranges_with_options(text, "foo", false, false);
        assert_eq!(ci.len(), 4);

        let ci_word = search_ranges_with_options(text, "foo", false, true);
        assert_eq!(ci_word.len(), 3); // Foo, foo, FOO (skips foobar)
    }

    #[test]
    fn goto_line_and_outline_navigation_work() {
        let mut ed = Editor::default();
        ed.text = String::from("fn alpha() {}\nfn beta() {}\n    let z = 1;");
        ed.refresh_after_text_change();
        ed.jump_to_line_col(3, None);
        assert_eq!(ed.position_of(ed.main_cursor().head), (2, 4));
        ed.jump_to_line_col(2, Some(4));
        assert_eq!(ed.position_of(ed.main_cursor().head), (1, 3));

        ed.cursors = vec![Cursor::new(0)];
        ed.apply(Action::NextOutlineItem, false);
        let after_first = ed.main_cursor().head;
        assert!(after_first > 0);
        ed.apply(Action::NextOutlineItem, false);
        assert!(ed.main_cursor().head > after_first);
        ed.apply(Action::PrevOutlineItem, false);
        assert_eq!(ed.main_cursor().head, after_first);
    }

    #[test]
    fn consecutive_blank_lines_do_not_panic_or_underflow_line_end() {
        let mut ed = Editor::default();
        ed.text = String::from("alpha\n\n\nbeta\n");
        ed.refresh_after_text_change();
        let line1 = ed.line_start_index(1);
        let line2 = ed.line_start_index(2);
        assert_eq!(col_to_byte_in(&ed.text, line2, 4), line2);
        ed.cursors = vec![Cursor::new(line2)];
        ed.apply(Action::MoveToLineEnd, false);
        assert_eq!(ed.main_cursor().head, line2);
        assert!(line_content_end_in(&ed.text, &ed.line_range(line1)) >= line1);
        assert!(line_content_end_in(&ed.text, &ed.line_range(line2)) >= line2);
    }

    #[test]
    fn copy_line_without_selection_includes_trailing_newline() {
        let mut ed = Editor::default();
        ed.text = String::from("alpha\nbeta\ngamma");
        ed.cursors = vec![Cursor::new(8)];
        assert_eq!(ed.selected_text_for_copy(), "beta\n");
        assert_eq!(ed.text, "alpha\nbeta\ngamma");
        assert_eq!(ed.cursors[0].head, 8);
    }

    #[test]
    fn copy_without_selection_deduplicates_same_line() {
        let mut ed = Editor::default();
        ed.text = String::from("alpha\nbeta");
        ed.cursors = vec![Cursor::new(1), Cursor::new(3)];
        assert_eq!(ed.selected_text_for_copy(), "alpha\n");
    }

    #[test]
    fn copy_without_selection_orders_cross_lines() {
        let mut ed = Editor::default();
        ed.text = String::from("alpha\nbeta\ngamma");
        ed.cursors = vec![Cursor::new(8), Cursor::new(1)];
        assert_eq!(ed.selected_text_for_copy(), "alpha\nbeta\n");
    }

    #[test]
    fn copy_empty_document_returns_empty_string() {
        let mut ed = Editor::default();
        ed.text.clear();
        ed.cursors = vec![Cursor::new(0)];
        assert_eq!(ed.selected_text_for_copy(), "");
    }

    #[test]
    fn copy_with_non_empty_selections_joins_with_newline() {
        let mut ed = Editor::default();
        ed.text = String::from("alpha\nbeta");
        ed.cursors = vec![
            Cursor { anchor: 0, head: 5 },
            Cursor {
                anchor: 6,
                head: 10,
            },
        ];
        assert_eq!(ed.selected_text_for_copy(), "alpha\nbeta");
    }

    #[test]
    fn cut_line_without_selection_deletes_line_and_undo_restores() {
        let mut ed = Editor::default();
        ed.text = String::from("alpha\nbeta\ngamma");
        ed.cursors = vec![Cursor::new(8)];
        assert_eq!(ed.cut_selections(), "beta\n");
        assert_eq!(ed.text, "alpha\ngamma");
        assert_eq!(ed.cursors[0].head, 8);
        assert_eq!(ed.status, "剪切整行");
        ed.undo();
        assert_eq!(ed.text, "alpha\nbeta\ngamma");
        assert_eq!(ed.cursors[0].head, 8);
    }

    #[test]
    fn cut_with_selection_keeps_collapsed_caret_without_extra_backspace() {
        let mut ed = Editor::default();
        ed.text = String::from("abcdef");
        ed.cursors = vec![Cursor { anchor: 0, head: 2 }, Cursor::new(4)];
        assert_eq!(ed.cut_selections(), "ab");
        assert_eq!(ed.text, "cdef");
        assert_eq!(ed.cursors[0].head, 0);
        assert_eq!(ed.cursors[1].head, 2);
    }

    #[test]
    fn cut_multiple_lines_without_selection_and_undo() {
        let mut ed = Editor::default();
        ed.text = String::from("alpha\nbeta\ngamma");
        ed.cursors = vec![Cursor::new(1), Cursor::new(8)];
        assert_eq!(ed.cut_selections(), "alpha\nbeta\n");
        assert_eq!(ed.text, "gamma");
        ed.undo();
        assert_eq!(ed.text, "alpha\nbeta\ngamma");
        assert_eq!(ed.cursors[0].head, 1);
        assert_eq!(ed.cursors[1].head, 8);
    }
}
