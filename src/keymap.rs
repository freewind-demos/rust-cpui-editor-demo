//! 可录制、可清除、可修改的快捷键表。
//!
//! 每个 [`Action`] 对应一个可选的 [`Shortcut`]。运行时内存配置，改动立即生效。

use cpui::{Key, Shortcut};

/// 编辑器里所有可绑定快捷键的操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    // 基础编辑
    Backspace,
    Delete,
    Enter,
    Tab,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    SelectAll,
    // 光标移动
    CursorLeft,
    CursorRight,
    CursorUp,
    CursorDown,
    LineStart,
    LineEnd,
    FileStart,
    FileEnd,
    WordLeft,
    WordRight,
    // 行操作
    DeleteLine,
    CopyLine,
    SplitLine,
    JoinLines,
    InsertLineAbove,
    InsertLineBelow,
    SwapLineUp,
    SwapLineDown,
    // 同词高亮
    HighlightWord,
    // AST 选区
    AstGrow,
    AstShrink,
    // 多光标
    AddCursorBelow,
    AddCursorAbove,
    SelectAllOccurrences,
    RemoveExtraCursors,
    // IDEA 风格行扩缩
    ExpandSelectionDown,
    ShrinkSelectionUp,
    // 括号跳转
    PrevBracket,
    MatchingBracket,
    // 查找替换
    Find,
    FindNext,
    Replace,
    ReplaceAll,
    // 面板
    ToggleKeymap,
}

impl Action {
    /// 所有操作，顺序即面板里的排列顺序。
    pub const ALL: &'static [Action] = &[
        Action::Backspace,
        Action::Delete,
        Action::Enter,
        Action::Tab,
        Action::Undo,
        Action::Redo,
        Action::Copy,
        Action::Cut,
        Action::Paste,
        Action::SelectAll,
        Action::CursorLeft,
        Action::CursorRight,
        Action::CursorUp,
        Action::CursorDown,
        Action::LineStart,
        Action::LineEnd,
        Action::FileStart,
        Action::FileEnd,
        Action::WordLeft,
        Action::WordRight,
        Action::DeleteLine,
        Action::CopyLine,
        Action::SplitLine,
        Action::JoinLines,
        Action::InsertLineAbove,
        Action::InsertLineBelow,
        Action::SwapLineUp,
        Action::SwapLineDown,
        Action::HighlightWord,
        Action::AstGrow,
        Action::AstShrink,
        Action::AddCursorBelow,
        Action::AddCursorAbove,
        Action::SelectAllOccurrences,
        Action::RemoveExtraCursors,
        Action::ExpandSelectionDown,
        Action::ShrinkSelectionUp,
        Action::PrevBracket,
        Action::MatchingBracket,
        Action::Find,
        Action::FindNext,
        Action::Replace,
        Action::ReplaceAll,
        Action::ToggleKeymap,
    ];

    /// 面板里显示的中文名。
    pub fn label(self) -> &'static str {
        match self {
            Action::Backspace => "退格删除",
            Action::Delete => "向前删除",
            Action::Enter => "换行拆分",
            Action::Tab => "插入缩进",
            Action::Undo => "撤销",
            Action::Redo => "重做",
            Action::Copy => "复制选区",
            Action::Cut => "剪切选区",
            Action::Paste => "粘贴",
            Action::SelectAll => "全选",
            Action::CursorLeft => "左移光标",
            Action::CursorRight => "右移光标",
            Action::CursorUp => "上移光标",
            Action::CursorDown => "下移光标",
            Action::LineStart => "跳到行首",
            Action::LineEnd => "跳到行尾",
            Action::FileStart => "跳到文件头",
            Action::FileEnd => "跳到文件尾",
            Action::WordLeft => "前一个词",
            Action::WordRight => "后一个词",
            Action::DeleteLine => "删除当前行",
            Action::CopyLine => "复制当前行",
            Action::SplitLine => "光标处拆行",
            Action::JoinLines => "合并相邻行",
            Action::InsertLineAbove => "上方插入行",
            Action::InsertLineBelow => "下方插入行",
            Action::SwapLineUp => "与上行交换",
            Action::SwapLineDown => "与下行交换",
            Action::HighlightWord => "高亮同词",
            Action::AstGrow => "AST 扩大选区",
            Action::AstShrink => "AST 缩减选区",
            Action::AddCursorBelow => "下方加光标",
            Action::AddCursorAbove => "上方加光标",
            Action::SelectAllOccurrences => "选中所有同名",
            Action::RemoveExtraCursors => "保留主光标",
            Action::ExpandSelectionDown => "选区向下扩一行",
            Action::ShrinkSelectionUp => "选区向上收一行",
            Action::PrevBracket => "跳到前一个括号",
            Action::MatchingBracket => "跳到配对括号",
            Action::Find => "查找",
            Action::FindNext => "查找下一个",
            Action::Replace => "替换",
            Action::ReplaceAll => "替换全部",
            Action::ToggleKeymap => "显示/隐藏快捷键面板",
        }
    }

    /// 出厂默认快捷键。`mod` 在 macOS 是 Command，其它平台是 Ctrl。
    fn default_shortcut(self) -> Option<Shortcut> {
        let s = match self {
            Action::Backspace => Shortcut::new(Key::Backspace),
            Action::Delete => Shortcut::new(Key::Delete),
            Action::Enter => Shortcut::new(Key::Enter),
            // Tab 是 cpui 的全局焦点切换键，canvas 无法 claim；绑成编辑键会与跳焦点冲突。
            Action::Tab => Shortcut::command('t'),
            Action::Undo => Shortcut::command('z'),
            Action::Redo => Shortcut::command('z').shift(),
            Action::Copy => Shortcut::command('c'),
            Action::Cut => Shortcut::command('x'),
            Action::Paste => Shortcut::command('v'),
            Action::SelectAll => Shortcut::command('a'),
            Action::CursorLeft => Shortcut::new(Key::Left),
            Action::CursorRight => Shortcut::new(Key::Right),
            Action::CursorUp => Shortcut::new(Key::Up),
            Action::CursorDown => Shortcut::new(Key::Down),
            Action::LineStart => Shortcut::new(Key::Home),
            Action::LineEnd => Shortcut::new(Key::End),
            Action::FileStart => Shortcut::command(Key::Home),
            Action::FileEnd => Shortcut::command(Key::End),
            Action::WordLeft => Shortcut::command(Key::Left),
            Action::WordRight => Shortcut::command(Key::Right),
            Action::DeleteLine => Shortcut::command('d').shift(),
            Action::CopyLine => Shortcut::command('d'),
            Action::SplitLine => Shortcut::command(Key::Enter),
            Action::JoinLines => Shortcut::command('j'),
            Action::InsertLineAbove => Shortcut::command(Key::Enter).shift(),
            Action::InsertLineBelow => Shortcut::command('o'),
            Action::SwapLineUp => Shortcut::command(Key::Up).alt(),
            Action::SwapLineDown => Shortcut::command(Key::Down).alt(),
            Action::HighlightWord => Shortcut::command('h'),
            Action::AstGrow => Shortcut::command(']'),
            Action::AstShrink => Shortcut::command('['),
            Action::AddCursorBelow => Shortcut::command(Key::Down).shift(),
            Action::AddCursorAbove => Shortcut::command(Key::Up).shift().alt(),
            Action::SelectAllOccurrences => Shortcut::command('g').shift(),
            Action::RemoveExtraCursors => Shortcut::new(Key::Escape),
            Action::ExpandSelectionDown => Shortcut::command('e').shift(),
            Action::ShrinkSelectionUp => Shortcut::command('e'),
            Action::PrevBracket => Shortcut::command('p').alt(),
            Action::MatchingBracket => Shortcut::new(Key::F2),
            Action::Find => Shortcut::command('f'),
            Action::FindNext => Shortcut::new(Key::F3),
            Action::Replace => Shortcut::command('r'),
            Action::ReplaceAll => Shortcut::command('r').shift(),
            Action::ToggleKeymap => Shortcut::new(Key::F1),
        };
        Some(s)
    }
}

/// 运行时快捷键配置。
pub struct Keymap {
    bindings: Vec<Option<Shortcut>>,
    /// 正在录制的动作索引（对应 `Action::ALL` 的下标）。
    pub recording: Option<usize>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap {
            bindings: Action::ALL.iter().map(|a| a.default_shortcut()).collect(),
            recording: None,
        }
    }
}

impl Keymap {
    pub fn get(&self, action: Action) -> Option<Shortcut> {
        let i = Action::ALL.iter().position(|a| *a == action)?;
        self.bindings[i]
    }

    /// 返回此快捷键对应的动作。后绑定的优先（面板里可修改，避免冲突时取最后一个）。
    pub fn action_for(&self, shortcut: Shortcut) -> Option<Action> {
        self.bindings
            .iter()
            .rposition(|s| *s == Some(shortcut))
            .map(|i| Action::ALL[i])
    }

    pub fn set_at(&mut self, index: usize, shortcut: Option<Shortcut>) {
        if let Some(slot) = self.bindings.get_mut(index) {
            *slot = shortcut;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_is_not_bound_as_plain_key() {
        // Tab 由 cpui 用于全局焦点切换，不能作为编辑操作的默认绑定。
        for &action in Action::ALL {
            if let Some(s) = action.default_shortcut() {
                assert_ne!(
                    s,
                    Shortcut::new(Key::Tab),
                    "{} 不应默认绑定裸 Tab",
                    action.label()
                );
            }
        }
    }

    #[test]
    fn default_bindings_are_unique() {
        let mut seen: Vec<Shortcut> = Vec::new();
        for &action in Action::ALL {
            if let Some(s) = action.default_shortcut() {
                assert!(
                    !seen.contains(&s),
                    "默认快捷键冲突: {} -> {}",
                    action.label(),
                    s
                );
                seen.push(s);
            }
        }
    }
}
