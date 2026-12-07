//! 个人习惯 IDEA 风格 33 条全量快捷键表：
//! - 100% 对齐 `keyshorts/spec` 与 React IDEA 编辑器；
//! - 支持语言能力裁剪（纯文本模式自动屏蔽注释/大纲/格式化命令与按键拦截）；
//! - 支持可配置“跳转时同时选中”修饰键（Shift / Ctrl / Alt / Cmd / 关闭）；
//! - 支持现场录制、清除、清空全部、冲突检测、恢复默认与本地持久化。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use cpui::{Key, KeyCode, Shortcut};
use serde::{Deserialize, Serialize};

use crate::ast::{LanguageCapabilities, LanguageFeature};

/// 跳转时可附加的“同时选中”修饰键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionModifier {
    Shift,
    Ctrl,
    Alt,
    Cmd,
}

impl SelectionModifier {
    pub const ALL: &'static [Option<SelectionModifier>] = &[
        Some(SelectionModifier::Shift),
        Some(SelectionModifier::Ctrl),
        Some(SelectionModifier::Alt),
        Some(SelectionModifier::Cmd),
        None,
    ];

    pub fn label(self) -> &'static str {
        if cfg!(target_vendor = "apple") {
            match self {
                SelectionModifier::Shift => "⇧ Shift",
                SelectionModifier::Ctrl => "⌃ Control",
                SelectionModifier::Alt => "⌥ Option",
                SelectionModifier::Cmd => "⌘ Command",
            }
        } else {
            match self {
                SelectionModifier::Shift => "Shift",
                SelectionModifier::Ctrl => "Ctrl",
                SelectionModifier::Alt => "Alt",
                SelectionModifier::Cmd => "Meta",
            }
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            SelectionModifier::Shift => "shift",
            SelectionModifier::Ctrl => "ctrl",
            SelectionModifier::Alt => "alt",
            SelectionModifier::Cmd => "meta",
        }
    }

    fn from_id(s: &str) -> Option<Self> {
        match s {
            "shift" => Some(SelectionModifier::Shift),
            "ctrl" => Some(SelectionModifier::Ctrl),
            "alt" => Some(SelectionModifier::Alt),
            "meta" | "cmd" => Some(SelectionModifier::Cmd),
            _ => None,
        }
    }

    fn is_held(self, s: Shortcut) -> bool {
        match self {
            SelectionModifier::Shift => s.mods.shift,
            SelectionModifier::Ctrl => s.mods.ctrl,
            SelectionModifier::Alt => s.mods.alt,
            SelectionModifier::Cmd => s.mods.cmd,
        }
    }

    fn strip_from(self, mut s: Shortcut) -> Shortcut {
        match self {
            SelectionModifier::Shift => s.mods.shift = false,
            SelectionModifier::Ctrl => s.mods.ctrl = false,
            SelectionModifier::Alt => s.mods.alt = false,
            SelectionModifier::Cmd => s.mods.cmd = false,
        }
        s
    }
}

/// 命令分组，供右侧速览栏与快捷键设置弹窗分类展示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandGroup {
    General,
    Navigation,
    LineEditing,
    MultiCursor,
    AstAndBrackets,
    SearchAndReplace,
}

impl CommandGroup {
    /// 侧边栏展示顺序（通用控制单独渲染在顶部设置区）。
    pub const SIDEBAR_GROUPS: &'static [CommandGroup] = &[
        CommandGroup::Navigation,
        CommandGroup::LineEditing,
        CommandGroup::MultiCursor,
        CommandGroup::AstAndBrackets,
        CommandGroup::SearchAndReplace,
    ];

    /// 完整分组列表（含通用控制）。
    pub const ALL: &'static [CommandGroup] = &[
        CommandGroup::General,
        CommandGroup::Navigation,
        CommandGroup::LineEditing,
        CommandGroup::MultiCursor,
        CommandGroup::AstAndBrackets,
        CommandGroup::SearchAndReplace,
    ];

    /// 按当前语言能力返回分组标题（无 AST 时“AST 与括号”降级为“选区与括号”）。
    pub fn display_title(self, caps: LanguageCapabilities) -> &'static str {
        match self {
            CommandGroup::General => "通用控制",
            CommandGroup::Navigation => "光标与词导航",
            CommandGroup::LineEditing => "行编辑",
            CommandGroup::MultiCursor => "多光标",
            CommandGroup::AstAndBrackets => {
                if caps.ast {
                    "AST 与括号"
                } else {
                    "选区与括号"
                }
            }
            CommandGroup::SearchAndReplace => "查找与替换",
        }
    }
}

/// 全量 33 条 IDEA 风格编辑器命令（1:1 对齐 `keyshorts/spec`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    // 通用控制 (1)
    CollapseToSingleCursor,
    // 光标与词导航 (7)
    MoveToLineStart,
    MoveToLineEnd,
    MoveToFileStart,
    MoveToFileEnd,
    MoveWordLeft,
    MoveWordRight,
    GotoLine,
    // 行编辑 (10)
    DeleteLine,
    DuplicateLine,
    SplitLine,
    JoinLines,
    InsertLineBelow,
    InsertLineAbove,
    MoveLineUp,
    MoveLineDown,
    ToggleLineComment,
    FormatCode,
    // 多光标 (5)
    CloneCaretBelow,
    CloneCaretAbove,
    SelectNextOccurrence,
    UnselectOccurrence,
    SelectAllOccurrences,
    // AST 与括号与大纲 (8)
    ExpandSelection,
    ShrinkSelection,
    JumpToEnclosingOpenBracket,
    JumpToInnerBracket,
    JumpToMatchingBracket,
    ShowOutline,
    PrevOutlineItem,
    NextOutlineItem,
    // 查找与替换 (2)
    OpenFind,
    OpenReplace,
}

impl Action {
    /// 全量 33 条命令列表。
    pub const ALL: &'static [Action] = &[
        Action::CollapseToSingleCursor,
        Action::MoveToLineStart,
        Action::MoveToLineEnd,
        Action::MoveToFileStart,
        Action::MoveToFileEnd,
        Action::MoveWordLeft,
        Action::MoveWordRight,
        Action::GotoLine,
        Action::DeleteLine,
        Action::DuplicateLine,
        Action::SplitLine,
        Action::JoinLines,
        Action::InsertLineBelow,
        Action::InsertLineAbove,
        Action::MoveLineUp,
        Action::MoveLineDown,
        Action::ToggleLineComment,
        Action::FormatCode,
        Action::CloneCaretBelow,
        Action::CloneCaretAbove,
        Action::SelectNextOccurrence,
        Action::UnselectOccurrence,
        Action::SelectAllOccurrences,
        Action::ExpandSelection,
        Action::ShrinkSelection,
        Action::JumpToEnclosingOpenBracket,
        Action::JumpToInnerBracket,
        Action::JumpToMatchingBracket,
        Action::ShowOutline,
        Action::PrevOutlineItem,
        Action::NextOutlineItem,
        Action::OpenFind,
        Action::OpenReplace,
    ];

    /// 持久化稳定标识符（与 `spec/src/types.ts` 一致）。
    pub fn id(self) -> &'static str {
        match self {
            Action::CollapseToSingleCursor => "collapseToSingleCursor",
            Action::MoveToLineStart => "moveToLineStart",
            Action::MoveToLineEnd => "moveToLineEnd",
            Action::MoveToFileStart => "moveToFileStart",
            Action::MoveToFileEnd => "moveToFileEnd",
            Action::MoveWordLeft => "moveWordLeft",
            Action::MoveWordRight => "moveWordRight",
            Action::GotoLine => "gotoLine",
            Action::DeleteLine => "deleteLine",
            Action::DuplicateLine => "duplicateLine",
            Action::SplitLine => "splitLine",
            Action::JoinLines => "joinLines",
            Action::InsertLineBelow => "insertLineBelow",
            Action::InsertLineAbove => "insertLineAbove",
            Action::MoveLineUp => "moveLineUp",
            Action::MoveLineDown => "moveLineDown",
            Action::ToggleLineComment => "toggleLineComment",
            Action::FormatCode => "formatCode",
            Action::CloneCaretBelow => "cloneCaretBelow",
            Action::CloneCaretAbove => "cloneCaretAbove",
            Action::SelectNextOccurrence => "selectNextOccurrence",
            Action::UnselectOccurrence => "unselectOccurrence",
            Action::SelectAllOccurrences => "selectAllOccurrences",
            Action::ExpandSelection => "expandSelection",
            Action::ShrinkSelection => "shrinkSelection",
            Action::JumpToEnclosingOpenBracket => "jumpToEnclosingOpenBracket",
            Action::JumpToInnerBracket => "jumpToInnerBracket",
            Action::JumpToMatchingBracket => "jumpToMatchingBracket",
            Action::ShowOutline => "showOutline",
            Action::PrevOutlineItem => "prevOutlineItem",
            Action::NextOutlineItem => "nextOutlineItem",
            Action::OpenFind => "openFind",
            Action::OpenReplace => "openReplace",
        }
    }

    /// 所属分组。
    pub fn group(self) -> CommandGroup {
        match self {
            Action::CollapseToSingleCursor => CommandGroup::General,
            Action::MoveToLineStart
            | Action::MoveToLineEnd
            | Action::MoveToFileStart
            | Action::MoveToFileEnd
            | Action::MoveWordLeft
            | Action::MoveWordRight
            | Action::GotoLine => CommandGroup::Navigation,
            Action::DeleteLine
            | Action::DuplicateLine
            | Action::SplitLine
            | Action::JoinLines
            | Action::InsertLineBelow
            | Action::InsertLineAbove
            | Action::MoveLineUp
            | Action::MoveLineDown
            | Action::ToggleLineComment
            | Action::FormatCode => CommandGroup::LineEditing,
            Action::CloneCaretBelow
            | Action::CloneCaretAbove
            | Action::SelectNextOccurrence
            | Action::UnselectOccurrence
            | Action::SelectAllOccurrences => CommandGroup::MultiCursor,
            Action::ExpandSelection
            | Action::ShrinkSelection
            | Action::JumpToEnclosingOpenBracket
            | Action::JumpToInnerBracket
            | Action::JumpToMatchingBracket
            | Action::ShowOutline
            | Action::PrevOutlineItem
            | Action::NextOutlineItem => CommandGroup::AstAndBrackets,
            Action::OpenFind | Action::OpenReplace => CommandGroup::SearchAndReplace,
        }
    }

    /// 命令标准中文名称。
    pub fn label(self) -> &'static str {
        match self {
            Action::CollapseToSingleCursor => "取消选区/多光标",
            Action::MoveToLineStart => "跳到行首",
            Action::MoveToLineEnd => "跳到行尾",
            Action::MoveToFileStart => "跳到文件头",
            Action::MoveToFileEnd => "跳到文件尾",
            Action::MoveWordLeft => "前跳一个词",
            Action::MoveWordRight => "后跳一个词",
            Action::GotoLine => "跳转到指定行",
            Action::DeleteLine => "删除当前行",
            Action::DuplicateLine => "复制行到下方",
            Action::SplitLine => "折成两行但光标不变",
            Action::JoinLines => "合并相邻两行",
            Action::InsertLineBelow => "下方插入新行",
            Action::InsertLineAbove => "上方插入新行",
            Action::MoveLineUp => "向上移动行",
            Action::MoveLineDown => "向下移动行",
            Action::ToggleLineComment => "注释/取消注释",
            Action::FormatCode => "格式化代码",
            Action::CloneCaretBelow => "向下增/收列光标",
            Action::CloneCaretAbove => "向上增/收列光标",
            Action::SelectNextOccurrence => "选中下一个匹配",
            Action::UnselectOccurrence => "回退上一个匹配",
            Action::SelectAllOccurrences => "选中全部匹配",
            Action::ExpandSelection => "AST 扩大选区",
            Action::ShrinkSelection => "AST 缩小选区",
            Action::JumpToEnclosingOpenBracket => "跳到外层左括号",
            Action::JumpToInnerBracket => "内收左括号",
            Action::JumpToMatchingBracket => "跳到匹配括号",
            Action::ShowOutline => "显示大纲",
            Action::PrevOutlineItem => "上一个大纲字段",
            Action::NextOutlineItem => "下一个大纲字段",
            Action::OpenFind => "查找",
            Action::OpenReplace => "替换",
        }
    }

    /// 按语言能力返回展示名称（纯文本模式下自动隐藏 "AST" 前缀）。
    pub fn display_label(self, caps: LanguageCapabilities) -> &'static str {
        if !caps.ast {
            match self {
                Action::ExpandSelection => return "扩大选区",
                Action::ShrinkSelection => return "缩小选区",
                _ => {}
            }
        }
        self.label()
    }

    /// 触发该命令所需的语言可选能力（`None` 表示所有模式包括纯文本均支持）。
    pub fn required_feature(self) -> Option<LanguageFeature> {
        match self {
            Action::ToggleLineComment => Some(LanguageFeature::Comment),
            Action::FormatCode => Some(LanguageFeature::Format),
            Action::ShowOutline | Action::PrevOutlineItem | Action::NextOutlineItem => {
                Some(LanguageFeature::Outline)
            }
            _ => None,
        }
    }

    /// 判断该命令在当前语言能力下是否启用。
    pub fn is_enabled(self, caps: LanguageCapabilities) -> bool {
        self.required_feature().is_none_or(|f| caps.supports(f))
    }

    /// 是否支持按住“跳转选中”修饰键同步扩展选区。
    pub fn supports_shift_extend(self) -> bool {
        matches!(
            self,
            Action::MoveToLineStart
                | Action::MoveToLineEnd
                | Action::MoveToFileStart
                | Action::MoveToFileEnd
                | Action::MoveWordLeft
                | Action::MoveWordRight
                | Action::JumpToEnclosingOpenBracket
                | Action::JumpToMatchingBracket
        )
    }

    /// 是否要求编辑器画布处于聚焦状态才可触发（面板级命令为 `false`）。
    pub fn requires_editor_focus(self) -> bool {
        !matches!(
            self,
            Action::GotoLine | Action::ShowOutline | Action::OpenFind | Action::OpenReplace
        )
    }

    /// 出厂默认快捷键（macOS 采用 `spec` 个人习惯 IDEA Classic 键位，非 Apple 自动回退 Ctrl 体系）。
    pub fn default_shortcut(self) -> Option<Shortcut> {
        let s = if cfg!(target_vendor = "apple") {
            match self {
                Action::CollapseToSingleCursor => Shortcut::new(Key::Escape),
                Action::MoveToLineStart => Shortcut::command(Key::Left),
                Action::MoveToLineEnd => Shortcut::command(Key::Right),
                Action::MoveToFileStart => Shortcut::command(Key::Up),
                Action::MoveToFileEnd => Shortcut::command(Key::Down),
                Action::MoveWordLeft => Shortcut::new(Key::Left).alt(),
                Action::MoveWordRight => Shortcut::new(Key::Right).alt(),
                Action::GotoLine => Shortcut::command('g'),
                Action::DeleteLine => Shortcut::command('y'),
                Action::DuplicateLine => Shortcut::command('d'),
                Action::SplitLine => Shortcut::command(Key::Enter),
                Action::JoinLines => Shortcut::command('j').shift(),
                Action::InsertLineBelow => Shortcut::new(Key::Enter).shift(),
                Action::InsertLineAbove => Shortcut::command(Key::Enter).shift(),
                Action::MoveLineUp => Shortcut::new(Key::Up).alt(),
                Action::MoveLineDown => Shortcut::new(Key::Down).alt(),
                Action::ToggleLineComment => Shortcut::command('/'),
                Action::FormatCode => Shortcut::command('l').alt(),
                Action::CloneCaretBelow => Shortcut::new(Key::Down).ctrl().shift(),
                Action::CloneCaretAbove => Shortcut::new(Key::Up).ctrl().shift(),
                Action::SelectNextOccurrence => Shortcut::new('g').ctrl(),
                Action::UnselectOccurrence => Shortcut::new('g').ctrl().shift(),
                Action::SelectAllOccurrences => Shortcut::command('g').ctrl(),
                Action::ExpandSelection => Shortcut::command('e'),
                Action::ShrinkSelection => Shortcut::command('e').shift(),
                Action::JumpToEnclosingOpenBracket => Shortcut::command('['),
                Action::JumpToInnerBracket => Shortcut::command('[').shift(),
                Action::JumpToMatchingBracket => Shortcut::command(']'),
                Action::ShowOutline => Shortcut::command(Key::F12),
                Action::PrevOutlineItem => Shortcut::new(Key::Up).ctrl(),
                Action::NextOutlineItem => Shortcut::new(Key::Down).ctrl(),
                Action::OpenFind => Shortcut::command('f'),
                Action::OpenReplace => Shortcut::command('r'),
            }
        } else {
            match self {
                Action::CollapseToSingleCursor => Shortcut::new(Key::Escape),
                Action::MoveToLineStart => Shortcut::new(Key::Home),
                Action::MoveToLineEnd => Shortcut::new(Key::End),
                Action::MoveToFileStart => Shortcut::new(Key::Home).ctrl(),
                Action::MoveToFileEnd => Shortcut::new(Key::End).ctrl(),
                Action::MoveWordLeft => Shortcut::new(Key::Left).ctrl(),
                Action::MoveWordRight => Shortcut::new(Key::Right).ctrl(),
                Action::GotoLine => Shortcut::new('g').ctrl(),
                Action::DeleteLine => Shortcut::new('y').ctrl(),
                Action::DuplicateLine => Shortcut::new('d').ctrl(),
                Action::SplitLine => Shortcut::new(Key::Enter).ctrl(),
                Action::JoinLines => Shortcut::new('j').ctrl().shift(),
                Action::InsertLineBelow => Shortcut::new(Key::Enter).shift(),
                Action::InsertLineAbove => Shortcut::new(Key::Enter).ctrl().alt(),
                Action::MoveLineUp => Shortcut::new(Key::Up).alt().shift(),
                Action::MoveLineDown => Shortcut::new(Key::Down).alt().shift(),
                Action::ToggleLineComment => Shortcut::new('/').ctrl(),
                Action::FormatCode => Shortcut::new('l').ctrl().alt(),
                Action::CloneCaretBelow => Shortcut::new(Key::Down).ctrl().alt(),
                Action::CloneCaretAbove => Shortcut::new(Key::Up).ctrl().alt(),
                Action::SelectNextOccurrence => Shortcut::new('j').alt(),
                Action::UnselectOccurrence => Shortcut::new('j').alt().shift(),
                Action::SelectAllOccurrences => Shortcut::new('j').ctrl().alt().shift(),
                Action::ExpandSelection => Shortcut::new('w').ctrl(),
                Action::ShrinkSelection => Shortcut::new('w').ctrl().shift(),
                Action::JumpToEnclosingOpenBracket => Shortcut::new('[').ctrl(),
                Action::JumpToInnerBracket => Shortcut::new('[').ctrl().shift(),
                Action::JumpToMatchingBracket => Shortcut::new('m').ctrl(),
                Action::ShowOutline => Shortcut::new(Key::F12).ctrl(),
                Action::PrevOutlineItem => Shortcut::new(Key::Up).ctrl(),
                Action::NextOutlineItem => Shortcut::new(Key::Down).ctrl(),
                Action::OpenFind => Shortcut::new('f').ctrl(),
                Action::OpenReplace => Shortcut::new('r').ctrl(),
            }
        };
        Some(s)
    }

    /// 根据稳定标识符反查命令。
    fn from_id(id: &str) -> Option<Action> {
        Action::ALL.iter().copied().find(|a| a.id() == id)
    }

    /// 根据枚举值反查在 `Action::ALL` 中的下标。
    pub fn index(self) -> usize {
        Action::ALL
            .iter()
            .position(|&a| a == self)
            .unwrap_or(0)
    }
}

/// 快捷键配置仓库：负责绑定读写、跳转选中修饰键、能力裁剪、冲突检测与持久化。
pub struct Keymap {
    bindings: Vec<Option<Shortcut>>,
    pub selection_modifier: Option<SelectionModifier>,
    /// 正在录制的动作索引（对应 `Action::ALL` 下标）。
    pub recording: Option<usize>,
    /// 持久化配置文件路径。
    storage_path: Option<PathBuf>,
}

impl Default for Keymap {
    fn default() -> Self {
        let storage_path = default_storage_path();
        let mut bindings: Vec<Option<Shortcut>> =
            Action::ALL.iter().map(|a| a.default_shortcut()).collect();
        let mut selection_modifier = Some(SelectionModifier::Shift);
        if let Some(ref path) = storage_path {
            load_into(&mut bindings, &mut selection_modifier, path);
        }
        Keymap {
            bindings,
            selection_modifier,
            recording: None,
            storage_path,
        }
    }
}

impl Keymap {
    /// 创建一个纯内存的默认快捷键表（不读写磁盘，供测试使用）。
    #[cfg(test)]
    pub fn in_memory() -> Self {
        Keymap {
            bindings: Action::ALL.iter().map(|a| a.default_shortcut()).collect(),
            selection_modifier: Some(SelectionModifier::Shift),
            recording: None,
            storage_path: None,
        }
    }

    /// 创建一个使用指定存储路径的快捷键表（供测试验证持久化往返）。
    #[cfg(test)]
    pub fn with_storage_path(path: PathBuf) -> Self {
        let mut bindings: Vec<Option<Shortcut>> =
            Action::ALL.iter().map(|a| a.default_shortcut()).collect();
        let mut selection_modifier = Some(SelectionModifier::Shift);
        load_into(&mut bindings, &mut selection_modifier, &path);
        Keymap {
            bindings,
            selection_modifier,
            recording: None,
            storage_path: Some(path),
        }
    }

    /// 读取指定命令当前的快捷键绑定。
    pub fn get(&self, action: Action) -> Option<Shortcut> {
        self.bindings[action.index()]
    }

    /// 返回按下标读取的快捷键。
    pub fn get_at(&self, index: usize) -> Option<Shortcut> {
        self.bindings.get(index).copied().flatten()
    }

    /// 在启用能力集内精确匹配快捷键对应的命令。
    pub fn action_for(&self, shortcut: Shortcut, caps: LanguageCapabilities) -> Option<Action> {
        self.bindings
            .iter()
            .enumerate()
            .find(|&(i, s)| *s == Some(shortcut) && Action::ALL[i].is_enabled(caps))
            .map(|(i, _)| Action::ALL[i])
    }

    /// 匹配命令或附加“跳转选中修饰键”的扩选命令；返回值 `(Action, extend_selection)`。
    pub fn match_with_shift(
        &self,
        shortcut: Shortcut,
        caps: LanguageCapabilities,
    ) -> Option<(Action, bool)> {
        // 1. 优先精确匹配，保证 ⇧⌘[ 优先命中“内收左括号”，而不是被拆成 ⌘[ + Shift。
        if let Some(action) = self.action_for(shortcut, caps) {
            return Some((action, false));
        }
        // 2. 若启用了跳转选中修饰键，剥离后检查是否命中支持扩选的导航/括号命令。
        if let Some(sel_mod) = self.selection_modifier
            && sel_mod.is_held(shortcut)
        {
            let base = sel_mod.strip_from(shortcut);
            if let Some(action) = self.action_for(base, caps)
                && action.supports_shift_extend()
            {
                return Some((action, true));
            }
        }
        None
    }

    /// 修改指定下标的绑定并落盘保存。
    pub fn set_at(&mut self, index: usize, shortcut: Option<Shortcut>) {
        if let Some(slot) = self.bindings.get_mut(index) {
            *slot = shortcut;
            self.save();
        }
    }

    /// 更新“跳转时同时选中”修饰键并落盘。
    pub fn set_selection_modifier(&mut self, next: Option<SelectionModifier>) {
        self.selection_modifier = next;
        self.save();
    }

    /// 清空全部快捷键与跳转选中修饰键。
    pub fn clear_all(&mut self) {
        for slot in &mut self.bindings {
            *slot = None;
        }
        self.selection_modifier = None;
        self.recording = None;
        self.save();
    }

    /// 恢复全部命令为出厂默认快捷键。
    pub fn reset_to_defaults(&mut self) {
        self.bindings = Action::ALL.iter().map(|a| a.default_shortcut()).collect();
        self.selection_modifier = Some(SelectionModifier::Shift);
        self.recording = None;
        self.save();
    }

    /// 检测某个启用中的命令是否与其他启用命令存在快捷键冲突。
    pub fn conflicts_for(&self, action: Action, caps: LanguageCapabilities) -> Vec<Action> {
        if !action.is_enabled(caps) {
            return Vec::new();
        }
        let Some(target) = self.get(action) else {
            return Vec::new();
        };
        Action::ALL
            .iter()
            .copied()
            .filter(|&other| {
                other != action && other.is_enabled(caps) && self.get(other) == Some(target)
            })
            .collect()
    }

    /// 把当前快捷键映射写入仓库根目录下的 `keymap.json`。
    fn save(&self) {
        let Some(ref path) = self.storage_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut bindings = BTreeMap::new();
        for (i, &action) in Action::ALL.iter().enumerate() {
            let value = self.bindings[i].and_then(|s| s.to_text());
            bindings.insert(action.id().to_string(), value);
        }
        let payload = KeymapFile {
            selection_modifier: self.selection_modifier.map(|m| m.id().to_string()),
            bindings,
        };
        if let Ok(json) = serde_json::to_string_pretty(&payload) {
            let _ = fs::write(path, format!("{json}\n"));
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeymapFile {
    selection_modifier: Option<String>,
    bindings: BTreeMap<String, Option<String>>,
}

fn is_repo_root(dir: &Path) -> bool {
    dir.join("Cargo.toml").is_file() && dir.join("src").join("keymap.rs").is_file()
}

fn find_repo_root_from(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| is_repo_root(dir))
        .map(Path::to_path_buf)
}

/// 定位当前仓库根目录下的 `keymap.json`（优先沿工作目录 / 可执行文件向上找 `Cargo.toml`，兜底用编译期 `CARGO_MANIFEST_DIR`）。
fn default_storage_path() -> Option<PathBuf> {
    let root = std::env::current_dir()
        .ok()
        .and_then(|d| find_repo_root_from(&d))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| find_repo_root_from(&p))
        })
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    Some(root.join("keymap.json"))
}

/// 从仓库内 `keymap.json` 恢复自定义快捷键绑定与选择修饰键。
fn load_into(
    bindings: &mut [Option<Shortcut>],
    selection_modifier: &mut Option<SelectionModifier>,
    path: &Path,
) {
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let Ok(parsed) = serde_json::from_str::<KeymapFile>(&content) else {
        return;
    };
    *selection_modifier = parsed
        .selection_modifier
        .as_deref()
        .and_then(SelectionModifier::from_id);
    for (id, val) in parsed.bindings {
        let Some(action) = Action::from_id(&id) else {
            continue;
        };
        let idx = action.index();
        match val.as_deref().map(str::trim) {
            None | Some("") => bindings[idx] = None,
            Some(text) => {
                if let Some(s) = Shortcut::parse(text) {
                    bindings[idx] = Some(s);
                }
            }
        }
    }
}

/// 判断一个快捷键是否可以作为录制结果（过滤无修饰纯字符输入，允许带修饰键或功能键/导航键）。
pub fn is_recordable_shortcut(s: Shortcut) -> bool {
    !(matches!(s.key, KeyCode::Char(_)) && s.mods == Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_CAPS: LanguageCapabilities = LanguageCapabilities {
        ast: true,
        comment: true,
        outline: true,
        format: true,
    };

    const PLAIN_CAPS: LanguageCapabilities = LanguageCapabilities {
        ast: false,
        comment: false,
        outline: false,
        format: false,
    };

    #[test]
    fn has_all_33_unique_default_commands() {
        assert_eq!(Action::ALL.len(), 33);
        let mut seen: Vec<Shortcut> = Vec::new();
        for &action in Action::ALL {
            let s = action.default_shortcut().expect("每个默认命令都有默认键位");
            assert_ne!(s, Shortcut::new(Key::Tab), "{} 不应绑定裸 Tab", action.label());
            assert!(
                !seen.contains(&s),
                "默认快捷键冲突: {} -> {}",
                action.label(),
                s
            );
            seen.push(s);
        }
    }

    #[test]
    fn exact_shift_binding_wins_over_selection_extension() {
        let km = Keymap::in_memory();
        // ⇧⌘[ 应精确命中 JumpToInnerBracket，而不是拆成 ⌘[ + Shift。
        let shift_cmd_open = Shortcut::command('[').shift();
        assert_eq!(
            km.match_with_shift(shift_cmd_open, FULL_CAPS),
            Some((Action::JumpToInnerBracket, false))
        );
        // ⇧⌘] 应剥离 Shift 命中 JumpToMatchingBracket + extend=true。
        let shift_cmd_close = Shortcut::command(']').shift();
        assert_eq!(
            km.match_with_shift(shift_cmd_close, FULL_CAPS),
            Some((Action::JumpToMatchingBracket, true))
        );
    }

    #[test]
    fn capability_filtering_disables_ast_outline_comment_format_in_plain_text() {
        let km = Keymap::in_memory();
        assert_eq!(
            km.match_with_shift(Shortcut::command('/'), FULL_CAPS),
            Some((Action::ToggleLineComment, false))
        );
        assert_eq!(km.match_with_shift(Shortcut::command('/'), PLAIN_CAPS), None);
        assert_eq!(
            km.match_with_shift(Shortcut::command(Key::F12), PLAIN_CAPS),
            None
        );
        assert_eq!(
            km.match_with_shift(Shortcut::command('l').alt(), PLAIN_CAPS),
            None
        );
        // 通用控制与导航在纯文本下仍然可用。
        assert_eq!(
            km.match_with_shift(Shortcut::command('e'), PLAIN_CAPS),
            Some((Action::ExpandSelection, false))
        );
    }

    #[test]
    fn storage_path_points_to_repo_keymap_json_and_round_trips() {
        let path = default_storage_path().expect("应能解析仓库根目录 keymap.json");
        assert_eq!(path.file_name().and_then(|s| s.to_str()), Some("keymap.json"));
        assert!(
            path.parent().is_some_and(is_repo_root),
            "配置路径必须落在仓库根目录下: {path:?}"
        );

        let temp_path = std::env::temp_dir().join(format!(
            "rust-cpui-editor-demo-test-{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&temp_path);

        let mut km = Keymap::with_storage_path(temp_path.clone());
        let custom = Shortcut::command('k').shift();
        km.set_at(Action::DuplicateLine.index(), Some(custom));
        km.set_at(Action::OpenReplace.index(), None);
        km.set_selection_modifier(Some(SelectionModifier::Alt));

        let reloaded = Keymap::with_storage_path(temp_path.clone());
        assert_eq!(reloaded.get(Action::DuplicateLine), Some(custom));
        assert_eq!(reloaded.get(Action::OpenReplace), None);
        assert_eq!(reloaded.selection_modifier, Some(SelectionModifier::Alt));

        let _ = fs::remove_file(&temp_path);
    }
}
