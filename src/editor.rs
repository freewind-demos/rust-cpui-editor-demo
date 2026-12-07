//! 自绘编辑器内核：文本缓冲、光标/选区、多光标、撤销栈与全部编辑操作。
//!
//! 位置统一用字节偏移；跨 UTF-8 边界的移动通过字符边界辅助函数完成。

use crate::ast::AstController;
use crate::keymap::Action;

/// 一个光标：`anchor` 是选区固定端，`head` 是活动端。两者相等时为空选区。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub anchor: usize,
    pub head: usize,
}

impl Cursor {
    fn new(at: usize) -> Cursor {
        Cursor { anchor: at, head: at }
    }

    fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Clone)]
struct Snapshot {
    text: String,
    cursors: Vec<Cursor>,
}

/// 查找替换状态。
#[derive(Default)]
pub struct FindState {
    pub query: String,
    pub replacement: String,
}

/// 编辑器全部状态。
pub struct Editor {
    pub text: String,
    /// 主光标在 `cursors[0]`，其余为多列光标。
    pub cursors: Vec<Cursor>,
    /// 所有同名Occurrence的高亮范围（同词高亮 / 选中所有同名）。
    pub word_highlights: Vec<std::ops::Range<usize>>,
    /// 查找命中的全部范围。
    pub find_matches: Vec<std::ops::Range<usize>>,
    pub find: FindState,
    /// 剪贴板（cpui 剪贴板在 ui() 里读写，这里暂存）。
    pub clipboard: String,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pub ast: AstController,
    /// 视图滚动（按行）。
    pub scroll_line: usize,
    /// 状态提示，显示在界面底部。
    pub status: String,
}

impl Default for Editor {
    fn default() -> Self {
        Editor {
            text: String::from(
                "fn main() {\n    let nums = [1, 2, 3];\n    for n in &nums {\n        println!(\"n = {}\", n);\n    }\n}\n",
            ),
            cursors: vec![Cursor::new(0)],
            word_highlights: Vec::new(),
            find_matches: Vec::new(),
            find: FindState::default(),
            clipboard: String::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            ast: AstController::new(),
            scroll_line: 0,
            status: String::from("就绪"),
        }
    }
}

impl Editor {
    fn main(&self) -> Cursor {
        self.cursors[0]
    }

    fn main_mut(&mut self) -> &mut Cursor {
        &mut self.cursors[0]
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
        self.clamp_cursors();
        self.refresh_derived();
    }

    /// 提交一次可撤销的修改：先存当前状态，再执行闭包。
    fn edit<F: FnOnce(&mut Editor)>(&mut self, f: F) {
        self.undo.push(self.snapshot());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        f(self);
        self.clamp_cursors();
        self.refresh_derived();
    }

    fn clamp_cursors(&mut self) {
        let len = self.text.len();
        for c in &mut self.cursors {
            c.anchor = c.anchor.min(len);
            c.head = c.head.min(len);
        }
    }

    /// 文本变化后重算依赖状态（AST、查找命中、同词高亮）。
    pub fn refresh_derived(&mut self) {
        self.ast.parse(&self.text);
        self.recompute_find();
        self.recompute_word_highlight();
    }

    // ---------- 字符 / 行边界辅助 ----------

    fn prev_char(&self, at: usize) -> usize {
        if at == 0 {
            return 0;
        }
        (1..=4)
            .filter(|n| at >= *n && self.text.is_char_boundary(at - *n))
            .max()
            .map(|n| at - n)
            .unwrap_or(0)
    }

    fn next_char(&self, at: usize) -> usize {
        if at >= self.text.len() {
            return self.text.len();
        }
        self.text[at..]
            .char_indices()
            .nth(1)
            .map(|(i, _)| at + i)
            .unwrap_or(self.text.len())
    }

    /// `offset` 所在行的字节范围（含行尾换行符）。
    pub fn line_range(&self, offset: usize) -> std::ops::Range<usize> {
        let off = offset.min(self.text.len());
        let start = self.text[..off].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let end = self.text[off..]
            .find('\n')
            .map(|i| off + i + 1)
            .unwrap_or(self.text.len());
        start..end
    }

    /// 行号（0 起）与 `line_range`。
    pub fn line_index(&self, offset: usize) -> usize {
        let off = offset.min(self.text.len());
        self.text[..off].bytes().filter(|&b| b == b'\n').count()
    }

    fn line_start_index(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        let mut n = 0;
        for (i, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                n += 1;
                if n == line {
                    return i + 1;
                }
            }
        }
        self.text.len()
    }

    fn line_count(&self) -> usize {
        self.text.bytes().filter(|&b| b == b'\n').count() + 1
    }

    /// 列偏移（字符数）转字节偏移。
    fn col_to_byte(&self, line_start: usize, col: usize) -> usize {
        let end = self.line_range(line_start).end;
        self.text[line_start..end]
            .char_indices()
            .nth(col)
            .map(|(i, _)| line_start + i)
            .unwrap_or(end)
    }

    /// 字节偏移在该行内的字符列。
    fn byte_to_col(&self, line_start: usize, offset: usize) -> usize {
        self.text[line_start..offset].chars().count()
    }

    // ---------- 光标移动 ----------

    fn move_to(&mut self, at: usize, extend: bool) {
        let c = self.main_mut();
        if extend {
            c.head = at;
        } else {
            c.anchor = at;
            c.head = at;
        }
    }

    fn move_line_start(&mut self, extend: bool) {
        let at = self.line_range(self.main().head).start;
        self.move_to(at, extend);
    }

    fn move_line_end(&mut self, extend: bool) {
        let r = self.line_range(self.main().head);
        let at = self.text[..r.end]
            .trim_end_matches(['\n', '\r'])
            .len();
        self.move_to(at, extend);
    }

    fn move_file_start(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    fn move_file_end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    fn is_word_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    /// 前一个词的起点：可连续调用。
    fn move_word_left(&mut self, extend: bool) {
        let mut at = self.main().head;
        let bytes = self.text.as_bytes();
        // 先跳过当前所在的词字符 / 空白
        while at > 0 {
            let prev = self.prev_char(at);
            let ch = self.text[prev..at].chars().next().unwrap_or(' ');
            if Self::is_word_char(ch) {
                at = prev;
            } else {
                break;
            }
        }
        while at > 0 {
            let prev = self.prev_char(at);
            let ch = self.text[prev..at].chars().next().unwrap_or(' ');
            if !Self::is_word_char(ch) {
                at = prev;
            } else {
                break;
            }
        }
        let _ = bytes;
        self.move_to(at, extend);
    }

    fn move_word_right(&mut self, extend: bool) {
        let mut at = self.main().head;
        while at < self.text.len() {
            let nxt = self.next_char(at);
            let ch = self.text[at..nxt].chars().next().unwrap_or(' ');
            if !Self::is_word_char(ch) {
                at = nxt;
            } else {
                break;
            }
        }
        while at < self.text.len() {
            let nxt = self.next_char(at);
            let ch = self.text[at..nxt].chars().next().unwrap_or(' ');
            if Self::is_word_char(ch) {
                at = nxt;
            } else {
                break;
            }
        }
        self.move_to(at, extend);
    }

    fn move_up(&mut self, extend: bool) {
        let head = self.main().head;
        let line = self.line_index(head);
        if line == 0 {
            return;
        }
        let prev_start = self.line_start_index(line - 1);
        let col = self.byte_to_col(self.line_range(head).start, head);
        let at = self.col_to_byte(prev_start, col);
        self.move_to(at, extend);
    }

    fn move_down(&mut self, extend: bool) {
        let head = self.main().head;
        let line = self.line_index(head);
        if line + 1 >= self.line_count() {
            return;
        }
        let next_start = self.line_start_index(line + 1);
        let col = self.byte_to_col(self.line_range(head).start, head);
        let at = self.col_to_byte(next_start, col);
        self.move_to(at, extend);
    }

    // ---------- 文本编辑（对所有光标同时生效） ----------

    /// 删除每个光标的选区，或退格删除一个字符。返回是否有改动。
    fn delete_selection_or(&mut self, forward: bool) {
        let mut any = false;
        // 从后往前处理，避免偏移互相影响
        let mut cursors = std::mem::take(&mut self.cursors);
        cursors.sort_by_key(|c| std::cmp::Reverse(c.head));
        let mut text = std::mem::take(&mut self.text);
        for c in &mut cursors {
            let (start, end) = if !c.is_empty() {
                let r = c.range();
                (r.start, r.end)
            } else if forward {
                (c.head, self_next_char(&text, c.head))
            } else {
                (self_prev_char(&text, c.head), c.head)
            };
            if start < end {
                text.replace_range(start..end, "");
                any = true;
                let at = start.min(text.len());
                *c = Cursor::new(at);
            }
        }
        // 去重主光标之外的重复位置
        cursors.sort_by_key(|c| c.head);
        cursors.dedup_by_key(|c| c.head);
        self.cursors = cursors;
        self.text = text;
        if any {
            self.status = if forward { "向前删除" } else { "退格删除" }.into();
        }
    }

    /// 在选区/光标处插入文本（所有光标）。
    pub fn insert_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.edit(|ed| {
            let mut cursors = std::mem::take(&mut ed.cursors);
            cursors.sort_by_key(|c| std::cmp::Reverse(c.head));
            let mut text = std::mem::take(&mut ed.text);
            for c in &mut cursors {
                let r = c.range();
                let (start, end) = (r.start, r.end);
                text.replace_range(start..end, s);
                let at = start + s.len();
                *c = Cursor::new(at);
            }
            cursors.sort_by_key(|c| c.head);
            cursors.dedup_by_key(|c| c.head);
            ed.cursors = cursors;
            ed.text = text;
            ed.status = format!("输入 {} 字符", s.chars().count());
        });
    }

    // ---------- 行操作 ----------

    fn delete_line(&mut self) {
        self.edit(|ed| {
            let r = ed.line_range(ed.main().head);
            ed.text.replace_range(r.clone(), "");
            let at = r.start.min(ed.text.len());
            *ed.main_mut() = Cursor::new(at);
            ed.truncate_to_single_cursor();
            ed.status = "删除当前行".into();
        });
    }

    fn copy_line(&mut self) {
        let r = self.line_range(self.main().head);
        let mut line = self.text[r.clone()].to_string();
        while line.ends_with('\n') || line.ends_with('\r') {
            line.pop();
        }
        self.clipboard = line;
        self.status = "复制当前行".into();
    }

    fn split_line(&mut self) {
        self.insert_text("\n");
    }

    fn join_lines(&mut self) {
        self.edit(|ed| {
            let line = ed.line_index(ed.main().head);
            if line + 1 >= ed.line_count() {
                ed.status = "已是最后一行".into();
                return;
            }
            let r1 = ed.line_range(ed.line_start_index(line));
            let start2 = ed.line_start_index(line + 1);
            let r2 = ed.line_range(start2);
            let mut a = ed.text[r1.clone()].trim_end_matches(['\n', '\r']).to_string();
            let b = ed.text[r2.clone()].trim_end_matches(['\n', '\r']).to_string();
            let joined = format!("{} {}", a.trim_end(), b.trim_start());
            a.clear();
            let range = r1.start..r2.end;
            ed.text.replace_range(range.clone(), &joined);
            *ed.main_mut() = Cursor::new(r1.start + joined.len().min(joined.len()));
            ed.truncate_to_single_cursor();
            ed.status = "合并相邻行".into();
        });
    }

    fn insert_line_above(&mut self) {
        self.edit(|ed| {
            let line = ed.line_index(ed.main().head);
            let start = ed.line_start_index(line);
            let indent = ed.line_indent(start);
            let insert = format!("{}\n", indent);
            ed.text.insert_str(start, &insert);
            *ed.main_mut() = Cursor::new(start + indent.len());
            ed.truncate_to_single_cursor();
            ed.status = "上方插入行".into();
        });
    }

    fn insert_line_below(&mut self) {
        self.edit(|ed| {
            let r = ed.line_range(ed.main().head);
            let indent = ed.line_indent(r.start);
            let insert = format!("\n{}", indent);
            ed.text.insert_str(r.end, &insert);
            let at = r.end + 1 + indent.len();
            *ed.main_mut() = Cursor::new(at.min(ed.text.len()));
            ed.truncate_to_single_cursor();
            ed.status = "下方插入行".into();
        });
    }

    fn line_indent(&self, line_start: usize) -> String {
        let r = self.line_range(line_start);
        self.text[r.start..r.end]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    }

    /// 交换当前行与相邻行，`dir = -1` 上、`1` 下。
    fn swap_line(&mut self, dir: i32) {
        self.edit(|ed| {
            let line = ed.line_index(ed.main().head);
            let other = line as i32 + dir;
            if other < 0 || other as usize >= ed.line_count() {
                ed.status = "没有相邻行可交换".into();
                return;
            }
            let cur = ed.line_range(ed.line_start_index(line));
            let oth = ed.line_range(ed.line_start_index(other as usize));
            if cur.start == oth.start {
                return;
            }
            let (first, second) = if dir < 0 {
                (oth.clone(), cur.clone())
            } else {
                (cur.clone(), oth.clone())
            };
            let a = ed.text[first.clone()].to_string();
            let b = ed.text[second.clone()].to_string();
            let start = first.start.min(second.start);
            let end = first.end.max(second.end);

            // 光标相对原行起点的偏移，交换后原行跟随到新位置，保持该偏移。
            let offset = ed.main().head.saturating_sub(cur.start).min(cur.end - cur.start);
            ed.text.replace_range(start..end, &format!("{}{}", b, a));
            // dir<0 原行移到 first 段；dir>0 原行移到 second 段（起点 = first.start + 邻行长度）。
            let new_cur_start = if dir < 0 { first.start } else { first.start + b.len() };
            let new_at = (new_cur_start + offset).min(ed.text.len());
            *ed.main_mut() = Cursor::new(new_at);
            ed.truncate_to_single_cursor();
            ed.status = if dir < 0 { "与上行交换" } else { "与下行交换" }.into();
        });
    }

    fn truncate_to_single_cursor(&mut self) {
        self.cursors.truncate(1);
    }
}

/// 与 `Editor` 中同名但作用于裸 `&str` 的字符边界辅助（借不到 self 时用）。
fn self_prev_char(text: &str, at: usize) -> usize {
    if at == 0 {
        return 0;
    }
    (1..=4)
        .filter(|n| at >= *n && text.is_char_boundary(at - *n))
        .max()
        .map(|n| at - n)
        .unwrap_or(0)
}

fn self_next_char(text: &str, at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    text[at..]
        .char_indices()
        .nth(1)
        .map(|(i, _)| at + i)
        .unwrap_or(text.len())
}

impl Editor {
    // ---------- 撤销 / 重做 ----------

    fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
            self.status = "撤销".into();
        }
    }

    fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
            self.status = "重做".into();
        }
    }

    // ---------- 剪贴板 / 全选 ----------

    fn selection_text(&self) -> String {
        let r = self.main().range();
        self.text[r].to_string()
    }

    fn copy_selection(&mut self) {
        let t = self.selection_text();
        if !t.is_empty() {
            self.clipboard = t;
            self.status = "复制选区".into();
        }
    }

    fn cut_selection(&mut self) {
        let t = self.selection_text();
        if t.is_empty() {
            return;
        }
        self.clipboard = t;
        self.edit(|ed| {
            let r = ed.main().range();
            let at = r.start.min(ed.text.len());
            ed.text.replace_range(r, "");
            *ed.main_mut() = Cursor::new(at);
            ed.truncate_to_single_cursor();
            ed.status = "剪切选区".into();
        });
    }

    fn paste(&mut self) {
        let t = self.clipboard.clone();
        self.insert_text(&t);
    }

    fn select_all(&mut self) {
        let len = self.text.len();
        let c = self.main_mut();
        c.anchor = 0;
        c.head = len;
        self.truncate_to_single_cursor();
        self.status = "全选".into();
        self.refresh_derived();
    }

    // ---------- 同词高亮 ----------

    /// 把主光标所在的词（或选区文本）在所有出现位置高亮。
    fn highlight_word(&mut self) {
        let word = {
            let c = self.main();
            if !c.is_empty() {
                self.text[c.range()].to_string()
            } else {
                self.word_at(c.head)
            }
        };
        if word.is_empty() {
            self.word_highlights.clear();
            self.status = "光标下没有词".into();
            return;
        }
        let mut ranges = Vec::new();
        let mut start = 0;
        while let Some(i) = self.text[start..].find(&word) {
            let s = start + i;
            ranges.push(s..s + word.len());
            start = s + word.len();
        }
        self.word_highlights = ranges;
        self.status = format!("高亮 \"{}\" 的 {} 处", word, self.word_highlights.len());
    }

    fn word_at(&self, at: usize) -> String {
        if at >= self.text.len() {
            return String::new();
        }
        let mut start = at;
        while start > 0 {
            let p = self_prev_char(&self.text, start);
            let ch = self.text[p..start].chars().next().unwrap_or(' ');
            if Self::is_word_char(ch) {
                start = p;
            } else {
                break;
            }
        }
        let mut end = at;
        while end < self.text.len() {
            let n = self_next_char(&self.text, end);
            let ch = self.text[end..n].chars().next().unwrap_or(' ');
            if Self::is_word_char(ch) {
                end = n;
            } else {
                break;
            }
        }
        if start == end {
            String::new()
        } else {
            self.text[start..end].to_string()
        }
    }

    fn recompute_word_highlight(&mut self) {
        if self.word_highlights.is_empty() {
            return;
        }
        let first = self.word_highlights[0].clone();
        // 文本编辑后旧范围可能越界或不再是字符边界，直接失效避免索引 panic。
        if first.start >= self.text.len()
            || first.end > self.text.len()
            || !self.text.is_char_boundary(first.start)
            || !self.text.is_char_boundary(first.end)
        {
            self.word_highlights.clear();
            return;
        }
        let word = self.text[first].to_string();
        let mut ranges = Vec::new();
        let mut start = 0;
        while let Some(i) = self.text[start..].find(&word) {
            let s = start + i;
            ranges.push(s..s + word.len());
            start = s + word.len();
        }
        self.word_highlights = ranges;
    }

    // ---------- AST 选区 ----------

    fn ast_grow(&mut self) {
        let head = self.main().head;
        let (start, end) = self.ast.grow(&self.text, head);
        let c = self.main_mut();
        c.anchor = start;
        c.head = end;
        self.truncate_to_single_cursor();
        self.status = format!("AST 扩大选区 [{}, {})", start, end);
    }

    fn ast_shrink(&mut self) {
        let head = self.main().head;
        let (start, end) = self.ast.shrink(&self.text, head);
        let c = self.main_mut();
        c.anchor = start;
        c.head = end;
        self.truncate_to_single_cursor();
        self.status = format!("AST 缩减选区 [{}, {})", start, end);
    }

    // ---------- 多光标 ----------

    fn add_cursor_below(&mut self) {
        let idx = self.line_index(self.main().head);
        if idx + 1 >= self.line_count() {
            self.status = "没有下一行".into();
            return;
        }
        let base_start = self.line_range(self.main().head).start;
        let col = self.byte_to_col(base_start, self.main().head);
        let next_start = self.line_start_index(idx + 1);
        let at = self.col_to_byte(next_start, col).min(self.text.len());
        if self.cursors.iter().any(|c| c.head == at) {
            return;
        }
        self.cursors.push(Cursor::new(at));
        self.status = format!("{} 个光标", self.cursors.len());
    }

    fn add_cursor_above(&mut self) {
        let idx = self.line_index(self.main().head);
        if idx == 0 {
            self.status = "没有上一行".into();
            return;
        }
        let base_start = self.line_range(self.main().head).start;
        let col = self.byte_to_col(base_start, self.main().head);
        let prev_start = self.line_start_index(idx - 1);
        let at = self.col_to_byte(prev_start, col).min(self.text.len());
        if self.cursors.iter().any(|c| c.head == at) {
            return;
        }
        self.cursors.push(Cursor::new(at));
        self.status = format!("{} 个光标", self.cursors.len());
    }

    fn select_all_occurrences(&mut self) {
        let word = {
            let c = self.main();
            if !c.is_empty() {
                self.text[c.range()].to_string()
            } else {
                self.word_at(c.head)
            }
        };
        if word.is_empty() {
            self.status = "光标下没有词".into();
            return;
        }
        self.word_highlights.clear();
        let mut start = 0;
        let mut cursors = Vec::new();
        while let Some(i) = self.text[start..].find(&word) {
            let s = start + i;
            cursors.push(Cursor { anchor: s, head: s + word.len() });
            self.word_highlights.push(s..s + word.len());
            start = s + word.len();
        }
        if !cursors.is_empty() {
            self.cursors = cursors;
            self.status = format!("选中 {} 处同名", self.cursors.len());
        }
    }

    fn remove_extra_cursors(&mut self) {
        let n = self.cursors.len();
        self.truncate_to_single_cursor();
        if n > 1 {
            self.status = "保留主光标".into();
        }
    }

    // ---------- IDEA 风格行扩缩 ----------

    /// 只移动活动端（head），固定端 anchor 不动，绝不产生第三个点。
    fn expand_selection_down(&mut self) {
        let head = self.main().head;
        let line = self.line_index(head);
        if line + 1 >= self.line_count() {
            self.status = "已到最后一行".into();
            return;
        }
        let next_start = self.line_start_index(line + 1);
        self.main_mut().head = next_start.min(self.text.len());
        self.status = "选区末端下移一行".into();
    }

    fn shrink_selection_up(&mut self) {
        let c = self.main();
        let head = c.head;
        let anchor = c.anchor;
        let head_line = self.line_index(head);
        if head_line == 0 {
            self.status = "已到第一行".into();
            return;
        }
        // 末端上移一行；若到达或越过固定端，收敛到固定端。
        let prev_start = self.line_start_index(head_line - 1);
        let new_head = if (head > anchor && prev_start < anchor) || (head < anchor && prev_start > anchor) {
            anchor
        } else {
            prev_start
        };
        self.main_mut().head = new_head.min(self.text.len());
        self.status = "选区末端上移一行".into();
    }

    // ---------- 括号跳转 ----------

    fn prev_bracket(&mut self) {
        let head = self.main().head;
        let bytes = self.text.as_bytes();
        let mut at = head;
        // 光标正好在括号后时，先看前一个字符自身
        if at > 0 && Self::is_bracket(bytes[at - 1] as char) {
            at -= 1;
        }
        while at > 0 {
            at -= 1;
            if Self::is_bracket(bytes[at] as char) {
                self.move_to(at, false);
                self.status = "跳到前一个括号".into();
                return;
            }
        }
        self.status = "前面没有括号".into();
    }

    fn is_bracket(c: char) -> bool {
        matches!(c, '(' | ')' | '[' | ']' | '{' | '}')
    }

    fn matching_bracket(&mut self) {
        let head = self.main().head;
        let bytes = self.text.as_bytes();
        let at = if head < self.text.len() && Self::is_bracket(bytes[head] as char) {
            Some(head)
        } else if head > 0 && Self::is_bracket(bytes[head - 1] as char) {
            Some(head - 1)
        } else {
            None
        };
        let Some(i) = at else {
            self.status = "当前位置不是括号".into();
            return;
        };
        let ch = bytes[i] as char;
        let (open, close, forward) = match ch {
            '(' => ('(', ')', true),
            '[' => ('[', ']', true),
            '{' => ('{', '}', true),
            ')' => ('(', ')', false),
            ']' => ('[', ']', false),
            '}' => ('{', '}', false),
            _ => unreachable!(),
        };
        let mut depth = 0i32;
        let positions: Box<dyn Iterator<Item = usize>> = if forward {
            Box::new(i..self.text.len())
        } else {
            Box::new((0..=i).rev())
        };
        for p in positions {
            let c = bytes[p] as char;
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    self.move_to(if forward { p } else { p }, false);
                    self.status = "跳到配对括号".into();
                    return;
                }
            }
        }
        self.status = "没有配对括号".into();
    }

    // ---------- 查找替换 ----------

    pub fn recompute_find(&mut self) {
        let q = self.find.query.clone();
        self.find_matches.clear();
        if q.is_empty() {
            return;
        }
        let mut start = 0;
        while let Some(i) = self.text[start..].find(&q) {
            let s = start + i;
            self.find_matches.push(s..s + q.len());
            start = s + q.len();
        }
    }

    pub fn on_find_query_changed(&mut self) {
        self.recompute_find();
        if let Some(r) = self.find_matches.first() {
            let s = r.start;
            self.main_mut().anchor = s;
            self.main_mut().head = s + self.find.query.len();
            self.truncate_to_single_cursor();
        }
        self.status = format!("查到 {} 处", self.find_matches.len());
    }

    fn find_next(&mut self) {
        if self.find_matches.is_empty() {
            self.status = "没有匹配".into();
            return;
        }
        let head = self.main().head;
        let next = self
            .find_matches
            .iter()
            .find(|r| r.start > head)
            .or_else(|| self.find_matches.first())
            .cloned()
            .unwrap();
        self.main_mut().anchor = next.start;
        self.main_mut().head = next.end;
        self.truncate_to_single_cursor();
        self.status = "查找下一个".into();
    }

    fn replace(&mut self) {
        let r = self.main().range();
        if r.is_empty() || self.text[r.clone()] != self.find.query {
            self.find_next();
        }
        let r = self.main().range();
        if !r.is_empty() && self.text[r.clone()] == self.find.query {
            let rep = self.find.replacement.clone();
            self.edit(|ed| {
                ed.text.replace_range(r.clone(), &rep);
                *ed.main_mut() = Cursor::new(r.start + rep.len());
                ed.status = "替换".into();
            });
        }
    }

    fn replace_all(&mut self) {
        let q = self.find.query.clone();
        if q.is_empty() {
            self.status = "查找词为空".into();
            return;
        }
        let rep = self.find.replacement.clone();
        let count = self.find_matches.len();
        self.edit(|ed| {
            ed.text = ed.text.replace(&q, &rep);
            *ed.main_mut() = Cursor::new(0);
            ed.status = format!("替换全部 {} 处", count);
        });
    }

    // ---------- 分发 ----------

    /// 执行一个操作。`extend` 表示光标移动时是否扩展选区（按住 Shift）。
    pub fn apply(&mut self, action: Action, extend: bool) {
        match action {
            Action::Backspace => {
                self.edit(|ed| ed.delete_selection_or(false));
            }
            Action::Delete => {
                self.edit(|ed| ed.delete_selection_or(true));
            }
            Action::Enter => self.split_line(),
            Action::Tab => self.insert_text("    "),
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::Copy => self.copy_selection(),
            Action::Cut => self.cut_selection(),
            Action::Paste => self.paste(),
            Action::SelectAll => self.select_all(),
            Action::CursorLeft => {
                let at = self_prev_char(&self.text, self.main().head);
                self.move_to(at, extend);
            }
            Action::CursorRight => {
                let at = self_next_char(&self.text, self.main().head);
                self.move_to(at, extend);
            }
            Action::CursorUp => self.move_up(extend),
            Action::CursorDown => self.move_down(extend),
            Action::LineStart => self.move_line_start(extend),
            Action::LineEnd => self.move_line_end(extend),
            Action::FileStart => self.move_file_start(extend),
            Action::FileEnd => self.move_file_end(extend),
            Action::WordLeft => self.move_word_left(extend),
            Action::WordRight => self.move_word_right(extend),
            Action::DeleteLine => self.delete_line(),
            Action::CopyLine => self.copy_line(),
            Action::SplitLine => self.split_line(),
            Action::JoinLines => self.join_lines(),
            Action::InsertLineAbove => self.insert_line_above(),
            Action::InsertLineBelow => self.insert_line_below(),
            Action::SwapLineUp => self.swap_line(-1),
            Action::SwapLineDown => self.swap_line(1),
            Action::HighlightWord => self.highlight_word(),
            Action::AstGrow => self.ast_grow(),
            Action::AstShrink => self.ast_shrink(),
            Action::AddCursorBelow => self.add_cursor_below(),
            Action::AddCursorAbove => self.add_cursor_above(),
            Action::SelectAllOccurrences => self.select_all_occurrences(),
            Action::RemoveExtraCursors => self.remove_extra_cursors(),
            Action::ExpandSelectionDown => self.expand_selection_down(),
            Action::ShrinkSelectionUp => self.shrink_selection_up(),
            Action::PrevBracket => self.prev_bracket(),
            Action::MatchingBracket => self.matching_bracket(),
            Action::Find => self.status = "在下方查找框输入".into(),
            Action::FindNext => self.find_next(),
            Action::Replace => self.replace(),
            Action::ReplaceAll => self.replace_all(),
            Action::ToggleKeymap => self.status = "切换快捷键面板".into(),
        }
    }

    /// 鼠标点击定位主光标：给定行号与字符列。
    pub fn click_at(&mut self, line: usize, col: usize, extend: bool) {
        let line = line.min(self.line_count().saturating_sub(1));
        let start = self.line_start_index(line);
        let at = self.col_to_byte(start, col).min(self.text.len());
        if extend {
            self.main_mut().head = at;
        } else {
            *self.main_mut() = Cursor::new(at);
        }
        self.status = format!("行 {} 列 {}", line + 1, col);
    }

    /// 计算某字节偏移的行号与列号，供绘制与命中测试使用。
    pub fn position_of(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.text.len());
        let line = self.line_index(offset);
        let start = self.line_start_index(line);
        (line, self.byte_to_col(start, offset))
    }

    /// 主光标选区范围。
    pub fn main_range(&self) -> std::ops::Range<usize> {
        self.main().range()
    }

    /// 主光标（供绘制使用）。
    pub fn main_cursor(&self) -> Cursor {
        self.main()
    }

    /// 给定行的起始字节偏移（供绘制使用）。
    pub fn line_start_index_pub(&self, line: usize) -> usize {
        self.line_start_index(line)
    }

    /// 行数（含末尾换行产生的空行），供绘制与内部保持一致。
    pub fn line_count_pub(&self) -> usize {
        self.line_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_line_down_keeps_cursor_on_moved_line() {
        let mut ed = Editor::default();
        ed.text = String::from("AAAA\nBBBB\nCCCC\n");
        ed.cursors = vec![Cursor::new(7)]; // 第 1 行 BBBB 的第 2 个字符后
        ed.apply(Action::SwapLineDown, false);
        assert_eq!(ed.text, "AAAA\nCCCC\nBBBB\n");
        // 原行 BBBB 现在从第 10 字节开始，光标应保持 +2 偏移 -> 12
        assert_eq!(ed.main().head, 12);
        assert_eq!(&ed.text[ed.main().range()], "");
    }

    #[test]
    fn swap_line_up_keeps_cursor_on_moved_line() {
        let mut ed = Editor::default();
        ed.text = String::from("AAAA\nBBBB\nCCCC\n");
        ed.cursors = vec![Cursor::new(7)]; // 第 1 行 BBBB
        ed.apply(Action::SwapLineUp, false);
        assert_eq!(ed.text, "BBBB\nAAAA\nCCCC\n");
        // 原行 BBBB 现在从第 0 字节开始，光标保持 +2 偏移 -> 2
        assert_eq!(ed.main().head, 2);
    }

    #[test]
    fn highlight_word_survives_text_shrink() {
        let mut ed = Editor::default();
        ed.text = String::from("let word = word;");
        ed.cursors = vec![Cursor::new(4)];
        ed.apply(Action::HighlightWord, false);
        assert!(!ed.word_highlights.is_empty());
        // 大幅删减文本：旧高亮范围 end 会超过新长度，刷新时不得 panic。
        ed.text = String::from("x");
        ed.refresh_derived();
        assert!(ed.word_highlights.is_empty());
    }

    #[test]
    fn one_insert_is_one_undo_step() {
        let mut ed = Editor::default();
        ed.text = String::from("ab");
        ed.cursors = vec![Cursor::new(2)];
        // 一次提交整段（模拟 IME 合并后的一次 insert_text）
        ed.insert_text("中文hello");
        assert_eq!(ed.text, "ab中文hello");
        ed.apply(Action::Undo, false);
        assert_eq!(ed.text, "ab", "一次插入应一次撤销回到原文");
    }

    #[test]
    fn swap_line_unequal_lengths() {
        let mut ed = Editor::default();
        ed.text = String::from("BB\nDDDD\n");
        ed.cursors = vec![Cursor::new(1)]; // 第 0 行 BB 的第 1 字符后
        ed.apply(Action::SwapLineDown, false);
        assert_eq!(ed.text, "DDDD\nBB\n");
        // 原行 BB 现在从第 5 字节开始，光标保持 +1 -> 6
        assert_eq!(ed.main().head, 6);
    }
}
