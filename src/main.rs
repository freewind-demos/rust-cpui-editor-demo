//! cpui IDEA 风格代码编辑器 demo。
//!
//! 基于 `ui.canvas(...).ime()` 自绘多光标编辑内核：
//! - 语法高亮由 `tree-sitter-highlight`（含 Markdown 语法注入与 TSX）与 `syntect` 兜底提供，自适应浅色/深色系统主题；
//! - AST 上下文、结构化大纲提取、IDEA 逐层扩缩选区、跳过注释/字符串的括号匹配与结构化格式化由 `tree-sitter` 提供；
//! - 全量 33 条 IDEA 命令支持语言能力裁剪、现场就地录制、跳转选中修饰键配置、冲突检测与本地持久化。

mod ast;
mod editor;
mod highlight;
mod keymap;
mod sample;

use std::time::{Duration, Instant};

use cpui::{
    App, Color, CursorIcon, Font, Key, KeyCode, Mods, Options, Place, Rect, Shortcut, Sizing, Ui,
};

use ast::{Lang, LanguageCapabilities, OutlineItemKind};
use editor::{ActiveOverlay, Editor, parse_line_col_input};
use highlight::Highlighter;
use keymap::{Action, CommandGroup, Keymap, SelectionModifier, is_recordable_shortcut};

const FONT_SIZE: f32 = 14.0;
const LINE_H: f32 = 21.0;
const GUTTER_W: f32 = 54.0;
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 8.0;

struct EditorApp {
    editor: Editor,
    keymap: Keymap,
    highlighter: Highlighter,
    /// 缓存的语法高亮片段（文本、语言或主题深浅模式变化时重算）。
    spans: Vec<highlight::Span>,
    span_key: (String, Lang, bool),
    /// 是否打开快捷键完整设置弹窗。
    show_keymap_modal: bool,
    /// 编辑器垂直与水平滚动偏移（逻辑像素）。
    scroll_y: f32,
    scroll_x: f32,
    /// 上一帧绘制测得的最大行宽，用于水平滚动边界。
    max_line_width: f32,
    /// 编辑区画布上一帧的逻辑尺寸。
    editor_size: (f32, f32),
    /// 首帧或操作后请求重新聚焦编辑区。
    refocus_editor: bool,
    /// 打开浮层时请求聚焦对应输入框。
    focus_search_pending: bool,
    focus_goto_pending: bool,
    focus_outline_pending: bool,
    /// 鼠标双击识别状态。
    last_click: Option<(Instant, (f32, f32))>,
    /// 是否正在拖动垂直滚动条。
    dragging_scrollbar: bool,
    scrollbar_grab_offset: f32,
}

impl Default for EditorApp {
    fn default() -> Self {
        EditorApp {
            editor: Editor::default(),
            keymap: Keymap::default(),
            highlighter: Highlighter::new(),
            spans: Vec::new(),
            span_key: (String::new(), Lang::Rust, false),
            show_keymap_modal: false,
            scroll_y: 0.0,
            scroll_x: 0.0,
            max_line_width: 0.0,
            editor_size: (800.0, 600.0),
            refocus_editor: true,
            focus_search_pending: false,
            focus_goto_pending: false,
            focus_outline_pending: false,
            last_click: None,
            dragging_scrollbar: false,
            scrollbar_grab_offset: 0.0,
        }
    }
}

impl EditorApp {
    fn ensure_spans(&mut self, is_dark: bool) {
        let key = (self.editor.text.clone(), self.editor.ast.lang, is_dark);
        if key != self.span_key {
            self.spans = self
                .highlighter
                .highlight(&self.editor.text, self.editor.ast.lang, is_dark);
            self.span_key = key;
        }
    }

    fn max_scroll_y(&self) -> f32 {
        let content_h = self.editor.line_count() as f32 * LINE_H + PAD_Y * 2.0;
        (content_h - self.editor_size.1).max(0.0)
    }

    fn max_scroll_x(&self) -> f32 {
        let view_code_w = (self.editor_size.0 - GUTTER_W - PAD_X * 2.0 - 16.0).max(0.0);
        (self.max_line_width - view_code_w).max(0.0)
    }

    /// 把主光标滚入编辑区可视范围之内。
    fn scroll_caret_into_view(&mut self, ui: &Ui<'_>) {
        let (vw, vh) = self.editor_size;
        if vw <= 0.0 || vh <= 0.0 {
            return;
        }
        let head = self.editor.main_cursor().head;
        let (row, _) = self.editor.position_of(head);
        let top = PAD_Y + row as f32 * LINE_H;
        let bottom = top + LINE_H;

        if top < self.scroll_y + PAD_Y {
            self.scroll_y = (top - PAD_Y).max(0.0);
        } else if bottom > self.scroll_y + vh - PAD_Y {
            self.scroll_y = (bottom - vh + PAD_Y).min(self.max_scroll_y());
        }

        let ls = self.editor.line_start_index(row);
        let font = Font::mono(FONT_SIZE);
        let caret_x = ui
            .font_system()
            .measure(font, &self.editor.text[ls..head.min(self.editor.text.len())]);
        let code_w = (vw - GUTTER_W - PAD_X * 2.0 - 16.0).max(40.0);
        if caret_x < self.scroll_x {
            self.scroll_x = caret_x.max(0.0);
        } else if caret_x > self.scroll_x + code_w {
            self.scroll_x = (caret_x - code_w).max(0.0);
        }
        self.editor.needs_scroll_to_caret = false;
    }

    /// 执行一条编辑器或浮层级命令。
    fn execute_action(&mut self, action: Action, extend: bool) {
        if !action.is_enabled(self.editor.capabilities()) {
            return;
        }
        match action {
            Action::OpenFind => {
                self.editor.open_search(false);
                self.focus_search_pending = true;
            }
            Action::OpenReplace => {
                self.editor.open_search(true);
                self.focus_search_pending = true;
            }
            Action::GotoLine => {
                self.editor.open_goto_line();
                self.focus_goto_pending = true;
            }
            Action::ShowOutline => {
                self.editor.apply(Action::ShowOutline, false);
                if self.editor.outline.open {
                    self.focus_outline_pending = true;
                } else {
                    self.refocus_editor = true;
                }
            }
            Action::CollapseToSingleCursor => {
                let had_overlay = self.editor.active_overlay != ActiveOverlay::None;
                self.editor.collapse_or_close_overlay();
                if had_overlay {
                    self.refocus_editor = true;
                }
            }
            other => {
                self.editor.apply(other, extend);
            }
        }
    }

    /// 处理快捷键录制：Escape 取消录制，任意非纯修饰键立即绑定并保存。
    fn handle_recording(&mut self, shortcuts: &[Shortcut]) -> bool {
        let Some(idx) = self.keymap.recording else {
            return false;
        };
        if shortcuts.iter().any(|s| *s == Shortcut::new(Key::Escape)) {
            self.keymap.recording = None;
            self.editor.status = String::from("已取消录制");
            return true;
        }
        if let Some(&s) = shortcuts.iter().find(|&&s| is_recordable_shortcut(s)) {
            let action = Action::ALL[idx];
            self.keymap.set_at(idx, Some(s));
            self.keymap.recording = None;
            self.editor.status = format!("{} 绑定为 {}", action.label(), s);
        }
        true
    }

    /// 返回当前过滤后的大纲条目索引列表（保留原数组索引以便直接跳转）。
    fn filtered_outline_indices(&self) -> Vec<usize> {
        let q = self.editor.outline.filter.trim().to_ascii_lowercase();
        self.editor
            .outline
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                q.is_empty()
                    || item.name.to_ascii_lowercase().contains(&q)
                    || outline_kind_label(item.kind).contains(&q)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    /// 分发编辑器键盘输入与快捷键，返回 `(是否产生状态变化, 是否消费了字符类快捷键)`。
    fn handle_keyboard(
        &mut self,
        ui: &mut Ui<'_>,
        editor_focused: bool,
        shortcuts: &[Shortcut],
        shift: bool,
        ime_composing: bool,
    ) -> (bool, bool) {
        let mut mutated = false;
        let mut consumed_char_shortcut = false;
        let caps = self.editor.capabilities();

        // 1. 快捷键设置弹窗打开时，优先拦截 Escape 关闭弹窗。
        if self.show_keymap_modal {
            if shortcuts.iter().any(|s| *s == Shortcut::new(Key::Escape)) {
                self.show_keymap_modal = false;
                self.refocus_editor = true;
                return (true, false);
            }
            return (false, false);
        }

        // 2. 输入法组合态期间不劫持任何快捷键，保证候选词选择与上屏正常。
        if ime_composing {
            return (false, false);
        }

        // 3. 大纲浮层开启时：Esc 关闭，ShowOutline 切换关闭，Up/Down/Enter 负责条目导航与跳转。
        if self.editor.outline.open {
            for &s in shortcuts {
                if s == Shortcut::new(Key::Escape) {
                    self.editor.close_outline();
                    self.refocus_editor = true;
                    return (true, false);
                }
                if let Some((Action::ShowOutline, _)) = self.keymap.match_with_shift(s, caps) {
                    self.editor.close_outline();
                    self.refocus_editor = true;
                    return (true, matches!(s.key, KeyCode::Char(_)));
                }
                let filtered = self.filtered_outline_indices();
                if !filtered.is_empty() {
                    if s.key == KeyCode::Named(Key::Down) {
                        self.editor.outline.selected_index =
                            (self.editor.outline.selected_index + 1) % filtered.len();
                        return (true, false);
                    }
                    if s.key == KeyCode::Named(Key::Up) {
                        self.editor.outline.selected_index = (self.editor.outline.selected_index
                            + filtered.len()
                            - 1)
                            % filtered.len();
                        return (true, false);
                    }
                    if s.key == KeyCode::Named(Key::Enter) {
                        let sel = self
                            .editor
                            .outline
                            .selected_index
                            .min(filtered.len() - 1);
                        let orig_idx = filtered[sel];
                        self.editor.select_outline_item(orig_idx);
                        self.refocus_editor = true;
                        return (true, false);
                    }
                }
            }
            return (false, false);
        }

        // 4. 查找栏或跳转行输入条打开时，裸 Escape 直接关闭并返回焦点。
        if self.editor.active_overlay != ActiveOverlay::None
            && shortcuts.iter().any(|s| *s == Shortcut::new(Key::Escape))
        {
            self.editor.close_active_overlay();
            self.refocus_editor = true;
            return (true, false);
        }

        // 5. 处理 33 条可配置绑定命令（含语言能力裁剪与跳转选中修饰键）。
        let mut handled_indices = Vec::new();
        for (i, &s) in shortcuts.iter().enumerate() {
            if let Some((action, extend)) = self.keymap.match_with_shift(s, caps) {
                if action.requires_editor_focus() && !editor_focused {
                    continue;
                }
                if action == Action::CollapseToSingleCursor
                    && self.editor.active_overlay == ActiveOverlay::None
                    && self.editor.cursors.len() <= 1
                    && self.editor.cursors.iter().all(|c| c.is_empty())
                {
                    continue;
                }
                self.execute_action(action, extend);
                handled_indices.push(i);
                mutated = true;
                if matches!(s.key, KeyCode::Char(_)) && !s.pastes_like() {
                    consumed_char_shortcut = true;
                }
            }
        }

        if !editor_focused {
            return (mutated, consumed_char_shortcut);
        }

        // 6. 处理基础编辑与标准系统键（退格/删除/删词/缩进/回车/方向键/Home/End/撤销重做/剪贴板/全选）。
        for (i, &s) in shortcuts.iter().enumerate() {
            if handled_indices.contains(&i) {
                continue;
            }
            if handle_builtin_editor_shortcut(&mut self.editor, ui, s, shift) {
                mutated = true;
                if matches!(s.key, KeyCode::Char(_)) {
                    consumed_char_shortcut = true;
                }
            }
        }

        (mutated, consumed_char_shortcut)
    }

    /// 把编辑区画布内的局部坐标转换成最接近的文本字节偏移（精确测量宽窄字符）。
    fn offset_at_point(&self, ui: &Ui<'_>, local_x: f32, local_y: f32) -> usize {
        let line_count = self.editor.line_count();
        let content_y = (local_y - PAD_Y + self.scroll_y).max(0.0);
        let row = ((content_y / LINE_H).floor() as usize).min(line_count.saturating_sub(1));

        let line_start = self.editor.line_start_index(row);
        let lr = self.editor.line_range(line_start);
        let line_end = self.editor.text[..lr.end]
            .trim_end_matches(['\n', '\r'])
            .len();
        let line_slice = &self.editor.text[line_start..line_end];

        let target_x = (local_x - GUTTER_W - PAD_X + self.scroll_x).max(0.0);
        let font = Font::mono(FONT_SIZE);
        let fonts = ui.font_system();

        let mut best_offset = line_start;
        let mut best_dist = target_x;
        for (idx, ch) in line_slice.char_indices() {
            let next = idx + ch.len_utf8();
            let w = fonts.measure(font, &line_slice[..next]);
            let dist = (w - target_x).abs();
            if dist <= best_dist {
                best_dist = dist;
                best_offset = line_start + next;
            } else {
                break;
            }
        }
        best_offset
    }
}

/// 判断一个快捷键是否为系统粘贴快捷键，避免跳过剪贴板文本提交。
trait ShortcutPasteExt {
    fn pastes_like(self) -> bool;
}

impl ShortcutPasteExt for Shortcut {
    fn pastes_like(self) -> bool {
        let cmd_or_ctrl = if cfg!(target_vendor = "apple") {
            self.mods.cmd
        } else {
            self.mods.ctrl
        };
        matches!(self.key, KeyCode::Char('v')) && cmd_or_ctrl && !self.mods.alt && !self.mods.shift
    }
}

/// 处理基础编辑器标准按键（不列入 33 条 IDEA 命令表，始终开箱即用）。
fn handle_builtin_editor_shortcut(
    ed: &mut Editor,
    ui: &mut Ui<'_>,
    s: Shortcut,
    shift: bool,
) -> bool {
    let Mods {
        cmd,
        ctrl,
        alt,
        shift: s_shift,
    } = s.mods;
    let is_cmd = if cfg!(target_vendor = "apple") {
        cmd && !ctrl && !alt
    } else {
        ctrl && !cmd && !alt
    };
    let word_mod = if cfg!(target_vendor = "apple") {
        alt && !cmd && !ctrl
    } else {
        ctrl && !cmd && !alt
    };

    match s.key {
        KeyCode::Named(Key::Backspace) if !cmd && !ctrl && !alt => {
            ed.delete_selection_or_char(false);
            true
        }
        KeyCode::Named(Key::Backspace) if word_mod => {
            ed.delete_word(false);
            true
        }
        KeyCode::Named(Key::Backspace) if is_cmd && !s_shift => {
            ed.delete_lines();
            true
        }
        KeyCode::Named(Key::Delete) if !cmd && !ctrl && !alt => {
            ed.delete_selection_or_char(true);
            true
        }
        KeyCode::Named(Key::Delete) if word_mod => {
            ed.delete_word(true);
            true
        }
        KeyCode::Named(Key::Enter) if !cmd && !ctrl && !alt => {
            ed.enter_with_indent();
            true
        }
        KeyCode::Named(Key::Left) if !cmd && !ctrl && !alt => {
            ed.move_left(shift || s_shift);
            true
        }
        KeyCode::Named(Key::Right) if !cmd && !ctrl && !alt => {
            ed.move_right(shift || s_shift);
            true
        }
        KeyCode::Named(Key::Up) if !cmd && !ctrl && !alt => {
            ed.move_up(shift || s_shift);
            true
        }
        KeyCode::Named(Key::Down) if !cmd && !ctrl && !alt => {
            ed.move_down(shift || s_shift);
            true
        }
        KeyCode::Named(Key::Home) if !cmd && !ctrl && !alt => {
            ed.apply(Action::MoveToLineStart, shift || s_shift);
            true
        }
        KeyCode::Named(Key::End) if !cmd && !ctrl && !alt => {
            ed.apply(Action::MoveToLineEnd, shift || s_shift);
            true
        }
        KeyCode::Named(Key::Home) if is_cmd => {
            ed.apply(Action::MoveToFileStart, shift || s_shift);
            true
        }
        KeyCode::Named(Key::End) if is_cmd => {
            ed.apply(Action::MoveToFileEnd, shift || s_shift);
            true
        }
        KeyCode::Char('z') if is_cmd && s_shift => {
            ed.redo();
            true
        }
        KeyCode::Char('z') if is_cmd && !s_shift => {
            ed.undo();
            true
        }
        KeyCode::Char('c') if is_cmd && !s_shift => {
            if let Some(text) = ed.selected_text_for_copy() {
                ui.copy_text(&text);
                ed.status = String::from("已复制");
            }
            true
        }
        KeyCode::Char('x') if is_cmd && !s_shift => {
            if let Some(text) = ed.cut_selections() {
                ui.copy_text(&text);
            }
            true
        }
        KeyCode::Char('a') if is_cmd && !s_shift => {
            ed.select_all();
            true
        }
        KeyCode::Char('t') if is_cmd => {
            ed.indent_selections(s_shift);
            true
        }
        _ => false,
    }
}

impl App for EditorApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let is_dark = ui.theme().is_dark();
        self.ensure_spans(is_dark);

        if self.editor.needs_scroll_to_caret {
            self.scroll_caret_into_view(ui);
        }

        let mut pending_action: Option<Action> = None;

        ui.column().fill().p(12).gap(8).children(|ui| {
            // ---- 顶部状态与操作栏 ----
            draw_top_bar(ui, self, &mut pending_action);

            // ---- 内嵌跳转到指定行输入条 ----
            if self.editor.goto_line.visible {
                draw_goto_line_bar(ui, self);
            }

            // ---- 内嵌查找替换栏 ----
            if self.editor.find.visible {
                draw_search_bar(ui, self);
            }

            // ---- 主体：左侧自绘编辑区 + 右侧可录制快捷键面板 ----
            let editor_resp = ui.row().w_fill().h_fill().gap(12).children(|ui| {
                let resp = ui
                    .column()
                    .fill()
                    .bordered()
                    .rounded_md()
                    .overflow_hidden()
                    .children(|ui| {
                        ui.canvas(Sizing::FILL, Sizing::FILL)
                            .ime()
                            .keys(&[
                                Key::Backspace,
                                Key::Delete,
                                Key::Enter,
                                Key::Left,
                                Key::Right,
                                Key::Up,
                                Key::Down,
                                Key::Home,
                                Key::End,
                            ])
                            .paint(|p| {
                                p.opaque();
                                draw_editor(p, self);
                            })
                    });

                draw_quick_keymap_sidebar(ui, self, &mut pending_action);
                resp
            });

            // ---- 事件处理（位于绘制之后） ----
            let shortcuts: Vec<Shortcut> = ui.input().shortcuts.clone();
            let shift = ui.input().shift;
            let alt_held = shortcuts.iter().any(|s| s.mods.alt);
            let ime_composing = !ui.input().preedit.is_empty();

            if self.refocus_editor
                && !self.show_keymap_modal
                && self.editor.active_overlay == ActiveOverlay::None
            {
                ui.focus(&editor_resp);
                self.refocus_editor = false;
            }

            if let Some(action) = pending_action {
                self.execute_action(action, false);
                if !matches!(
                    action,
                    Action::OpenFind | Action::OpenReplace | Action::GotoLine | Action::ShowOutline
                ) {
                    ui.focus(&editor_resp);
                }
                ui.request_repaint();
            }

            // 录制态优先拦截（支持右侧边栏就地录制及设置弹窗录制）。
            if self.handle_recording(&shortcuts) {
                ui.request_repaint();
                return;
            }

            let modal_blocking = self.show_keymap_modal || self.editor.outline.open;

            // 鼠标滚轮、点击定位、Alt+Click 增减光标、双击选词、拖拽选区与滚动条交互。
            let mut mutated = false;
            if !modal_blocking {
                let rect = editor_resp.rect();
                if let Some((px, py)) = ui.pointer() {
                    let inside = px >= rect.x
                        && px <= rect.x + rect.w
                        && py >= rect.y
                        && py <= rect.y + rect.h;
                    let local_x = px - rect.x;
                    let local_y = py - rect.y;

                    if inside {
                        ui.set_cursor(CursorIcon::Text);

                        let dy = ui.input().scroll;
                        let dx = ui.input().scroll_x;
                        if dy != 0.0 || dx != 0.0 {
                            self.scroll_y =
                                (self.scroll_y + dy).clamp(0.0, self.max_scroll_y());
                            self.scroll_x =
                                (self.scroll_x + dx).clamp(0.0, self.max_scroll_x());
                            mutated = true;
                        }
                    }

                    if let Some((thumb_top, thumb_len, track_h)) =
                        scrollbar_geometry(self.editor.line_count(), self.editor_size, self.scroll_y)
                    {
                        let on_bar = inside && local_x >= rect.w - 14.0;
                        if ui.input().pressed && on_bar {
                            self.dragging_scrollbar = true;
                            if local_y >= thumb_top && local_y <= thumb_top + thumb_len {
                                self.scrollbar_grab_offset = local_y - thumb_top;
                            } else {
                                self.scrollbar_grab_offset = thumb_len * 0.5;
                            }
                            mutated = true;
                        } else if self.dragging_scrollbar && ui.input().down && track_h > thumb_len {
                            let ratio = ((local_y - self.scrollbar_grab_offset - 4.0)
                                / (track_h - thumb_len))
                                .clamp(0.0, 1.0);
                            self.scroll_y = ratio * self.max_scroll_y();
                            mutated = true;
                        }
                    }
                    if ui.input().released || !ui.input().down {
                        self.dragging_scrollbar = false;
                    }

                    if !self.dragging_scrollbar && inside {
                        if ui.input().pressed {
                            let now = Instant::now();
                            let is_double = self.last_click.is_some_and(|(t, (lx, ly))| {
                                now.duration_since(t) < Duration::from_millis(360)
                                    && (lx - local_x).hypot(ly - local_y) < 5.0
                            });
                            let offset = self.offset_at_point(ui, local_x, local_y);
                            if alt_held {
                                self.editor.toggle_cursor_at(offset);
                                self.last_click = None;
                            } else if is_double {
                                self.editor.select_word_at_offset(offset);
                                self.last_click = None;
                            } else {
                                self.editor.click_offset(offset, shift);
                                self.last_click = Some((now, (local_x, local_y)));
                            }
                            mutated = true;
                        } else if ui.input().down && editor_resp.focused() && !alt_held {
                            let offset = self.offset_at_point(ui, local_x, local_y);
                            if offset != self.editor.main_cursor().head {
                                self.editor.click_offset(offset, true);
                                mutated = true;
                            }
                        }
                    }
                }

                let (kb_mutated, consumed_char_shortcut) = self.handle_keyboard(
                    ui,
                    editor_resp.focused(),
                    &shortcuts,
                    shift,
                    ime_composing,
                );
                if kb_mutated {
                    mutated = true;
                }

                if let Some(ime) = ui.ime_on(&editor_resp)
                    && (!consumed_char_shortcut || ime.pasted())
                {
                    let committed: String = ime.text().chars().filter(|&c| c != '\r').collect();
                    if !committed.is_empty() {
                        self.editor.insert_text(&committed);
                        mutated = true;
                    }
                }
            } else {
                let (kb_mutated, _) = self.handle_keyboard(
                    ui,
                    editor_resp.focused(),
                    &shortcuts,
                    shift,
                    ime_composing,
                );
                if kb_mutated {
                    mutated = true;
                }
            }

            if mutated || self.editor.needs_scroll_to_caret || self.refocus_editor {
                ui.request_repaint();
            }
        });

        // ---- 大纲浮层弹窗 ----
        if self.editor.outline.open {
            draw_outline_modal(ui, self);
        }

        // ---- 快捷键完整设置弹窗 ----
        if self.show_keymap_modal {
            draw_keymap_modal(ui, self);
        }
    }
}

/// 绘制顶部状态与操作栏。
fn draw_top_bar(ui: &mut Ui<'_>, app: &mut EditorApp, pending_action: &mut Option<Action>) {
    let main = app.editor.main_cursor();
    let (row, col) = app.editor.position_of(main.head);
    let cursor_count = app.editor.cursors.len();
    let caps = app.editor.capabilities();

    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.text(format!("Ln {}, Col {}", row + 1, col + 1));

        if cursor_count > 1 {
            ui.badge(format!("光标 {cursor_count}")).primary();
        } else {
            ui.badge("光标 1");
        }

        let ast_label = if caps.ast {
            format!("AST: {}", app.editor.ast_node_type)
        } else {
            format!("区间: {}", app.editor.ast_node_type)
        };
        ui.badge(ast_label);
        ui.text(&app.editor.status).muted();

        ui.spacer();

        // 语言切换下拉框（支持 7 种语言/纯文本模式）。
        let mut selected_lang = app.editor.ast.lang;
        let lang_options: Vec<(Lang, &'static str)> =
            Lang::all().iter().map(|&l| (l, l.label())).collect();
        if ui.select(&mut selected_lang, &lang_options).w(122).changed() {
            app.editor.switch_language(selected_lang);
            app.scroll_y = 0.0;
            app.scroll_x = 0.0;
            app.refocus_editor = true;
        }

        if caps.format && ui.button("格式化").outline().clicked() {
            *pending_action = Some(Action::FormatCode);
        }
        if caps.outline && ui.button("大纲").outline().clicked() {
            *pending_action = Some(Action::ShowOutline);
        }
        if ui.button("跳行").outline().clicked() {
            *pending_action = Some(Action::GotoLine);
        }
        if ui.button("查找").outline().clicked() {
            *pending_action = Some(Action::OpenFind);
        }
        if ui.button("替换").outline().clicked() {
            *pending_action = Some(Action::OpenReplace);
        }
        if ui.button("快捷键").outline().clicked() {
            app.show_keymap_modal = true;
            app.keymap.recording = None;
        }
        if ui.button("重置").outline().clicked() {
            app.editor.reset_sample();
            app.scroll_y = 0.0;
            app.scroll_x = 0.0;
            app.refocus_editor = true;
        }
    });
}

/// 绘制内嵌跳转到指定行输入条（支持 `行` 或 `行:列`）。
fn draw_goto_line_bar(ui: &mut Ui<'_>, app: &mut EditorApp) {
    let total_lines = app.editor.line_count();
    let parsed = parse_line_col_input(&app.editor.goto_line.input);

    ui.row()
        .w_fill()
        .px(12)
        .py(8)
        .gap(8)
        .items_center()
        .bg_muted()
        .rounded_md()
        .children(|ui| {
            ui.text("行:列").text_sm().muted();

            let inp = ui
                .text_input(&mut app.editor.goto_line.input)
                .placeholder(format!("1 ~ {total_lines}（如 18 或 18:5）"))
                .w(210)
                .response();
            if app.focus_goto_pending {
                ui.focus(&inp);
                app.focus_goto_pending = false;
            }
            if inp.submitted()
                && let Some((line, col)) = parsed
            {
                app.editor.jump_to_line_col(line, col);
                app.refocus_editor = true;
            }

            ui.text(format!("共 {total_lines} 行")).text_sm().muted();

            if ui
                .button("跳转")
                .outline()
                .disabled(parsed.is_none())
                .clicked()
                && let Some((line, col)) = parsed
            {
                app.editor.jump_to_line_col(line, col);
                app.refocus_editor = true;
            }

            ui.spacer();

            if ui.button("关闭").ghost().clicked() {
                app.editor.close_goto_line();
                app.refocus_editor = true;
            }
        });
}

/// 绘制内嵌查找与替换条（含大小写敏感 `Aa` 与全词匹配 `W` 选项）。
fn draw_search_bar(ui: &mut Ui<'_>, app: &mut EditorApp) {
    let match_status = if app.editor.find.query.is_empty() {
        String::from("0 / 0")
    } else if app.editor.find.matches.is_empty() {
        String::from("无匹配")
    } else {
        let cur = app.editor.find.active_index.unwrap_or(0) + 1;
        format!("{cur} / {}", app.editor.find.matches.len())
    };
    let has_matches = !app.editor.find.matches.is_empty();
    let has_active = app.editor.find.active_index.is_some();
    let shift = ui.input().shift;

    ui.column()
        .w_fill()
        .px(12)
        .py(8)
        .gap(6)
        .bg_muted()
        .rounded_md()
        .children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                let q = ui
                    .text_input(&mut app.editor.find.query)
                    .placeholder("查找...")
                    .w(220)
                    .response();
                if app.focus_search_pending {
                    ui.focus(&q);
                    app.focus_search_pending = false;
                }
                if q.changed() {
                    app.editor.on_find_query_changed();
                }
                if q.submitted() {
                    if shift {
                        app.editor.find_prev();
                    } else {
                        app.editor.find_next();
                    }
                }

                if ui
                    .toggle(&mut app.editor.find.case_sensitive, "Aa")
                    .small()
                    .outline()
                    .tooltip("区分大小写")
                    .changed()
                {
                    app.editor.on_find_query_changed();
                }
                if ui
                    .toggle(&mut app.editor.find.whole_word, "W")
                    .small()
                    .outline()
                    .tooltip("全词匹配")
                    .changed()
                {
                    app.editor.on_find_query_changed();
                }

                ui.text(&match_status).muted().w(68.0);

                if ui.button("上一个").outline().disabled(!has_matches).clicked() {
                    app.editor.find_prev();
                }
                if ui.button("下一个").outline().disabled(!has_matches).clicked() {
                    app.editor.find_next();
                }
                if ui
                    .button(if app.editor.find.replace_mode {
                        "收起替换"
                    } else {
                        "替换"
                    })
                    .outline()
                    .clicked()
                {
                    app.editor.find.replace_mode = !app.editor.find.replace_mode;
                    app.editor.active_overlay = if app.editor.find.replace_mode {
                        ActiveOverlay::Replace
                    } else {
                        ActiveOverlay::Find
                    };
                }

                ui.spacer();

                if ui.button("关闭").ghost().clicked() {
                    app.editor.close_search();
                    app.refocus_editor = true;
                }
            });

            if app.editor.find.replace_mode {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    let r = ui
                        .text_input(&mut app.editor.find.replacement)
                        .placeholder("替换为...")
                        .w(220)
                        .response();
                    if r.submitted() {
                        app.editor.replace_current();
                    }
                    if ui.button("替换").outline().disabled(!has_active).clicked() {
                        app.editor.replace_current();
                    }
                    if ui
                        .button("全部替换")
                        .outline()
                        .disabled(!has_matches)
                        .clicked()
                    {
                        app.editor.replace_all();
                    }
                });
            }
        });
}

/// 绘制大纲弹窗（支持搜索过滤、光标活跃符号高亮、键盘上下回车与点击跳转）。
fn draw_outline_modal(ui: &mut Ui<'_>, app: &mut EditorApp) {
    let t = ui.theme();
    let (_, scrim_resp) = ui
        .overlay(Place::Fill)
        .fill()
        .bg(t.scrim)
        .children_with_response(|_| {});
    if scrim_resp.clicked() {
        app.editor.close_outline();
        app.refocus_editor = true;
        ui.request_repaint();
        return;
    }

    let file_name = app.editor.ast.lang.file_name();
    let shortcut_label = app
        .keymap
        .get(Action::ShowOutline)
        .map(|s| s.to_string())
        .unwrap_or_default();
    let filtered = app.filtered_outline_indices();
    if !filtered.is_empty() && app.editor.outline.selected_index >= filtered.len() {
        app.editor.outline.selected_index = 0;
    }
    let active_idx = app.editor.outline.active_index;
    let selected_idx = app.editor.outline.selected_index;
    let mut jump_to: Option<usize> = None;

    ui.overlay(Place::Center)
        .w(520.0)
        .h(480.0)
        .p(16)
        .gap(10)
        .bg_surface()
        .bordered()
        .rounded_lg()
        .shadow(32, 12, t.shadow)
        .children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.heading("文件大纲");
                ui.badge(file_name);
                if !shortcut_label.is_empty() {
                    ui.badge(shortcut_label);
                }
                ui.spacer();
                if ui.button("关闭").ghost().clicked() {
                    app.editor.close_outline();
                    app.refocus_editor = true;
                    ui.request_repaint();
                }
            });

            let filter_resp = ui
                .text_input(&mut app.editor.outline.filter)
                .placeholder("过滤大纲符号名称或类型...")
                .w_fill()
                .response();
            if app.focus_outline_pending {
                ui.focus(&filter_resp);
                app.focus_outline_pending = false;
            }
            if filter_resp.changed() {
                app.editor.outline.selected_index = 0;
            }

            ui.separator();

            ui.scroll().w_fill().h_fill().gap(2).pr(4).children(|ui| {
                if filtered.is_empty() {
                    ui.row().p(16).children(|ui| {
                        ui.text("当前无匹配的大纲符号").muted();
                    });
                    return;
                }

                for (pos, &orig_idx) in filtered.iter().enumerate() {
                    let item = &app.editor.outline.items[orig_idx];
                    let is_selected = pos == selected_idx;
                    let is_cursor_active = active_idx == Some(orig_idx);
                    let indent = 8 + (item.depth as u32) * 18;

                    let mut row_builder = ui
                        .row()
                        .w_fill()
                        .pl(indent)
                        .pr(10)
                        .py(6)
                        .gap(8)
                        .items_center()
                        .rounded_sm();
                    if is_selected {
                        row_builder = row_builder.bg(with_alpha(t.accent, 0.16));
                    } else if is_cursor_active {
                        row_builder = row_builder.bg(with_alpha(t.muted, 0.75));
                    }

                    let (_, row_resp) = row_builder
                        .hover(|s| s.bg(t.muted))
                        .children_with_response(|ui| {
                            if matches!(
                                item.kind,
                                OutlineItemKind::Class
                                    | OutlineItemKind::Struct
                                    | OutlineItemKind::Interface
                                    | OutlineItemKind::Trait
                            ) {
                                ui.badge(item.kind.badge()).primary();
                            } else {
                                ui.badge(item.kind.badge());
                            }
                            ui.text(&item.name);
                            if is_cursor_active {
                                ui.badge("当前");
                            }
                            ui.spacer();
                            ui.text(format!(":{}", item.line)).text_sm().muted();
                        });

                    if row_resp.hovered() {
                        ui.set_cursor(CursorIcon::Pointer);
                    }
                    if row_resp.clicked() {
                        jump_to = Some(orig_idx);
                    }
                }
            });
        });

    if let Some(orig_idx) = jump_to {
        app.editor.select_outline_item(orig_idx);
        app.refocus_editor = true;
        ui.request_repaint();
    }
}

/// 绘制右侧紧凑快捷键设置与速览面板：
/// - 顶部通用控制（清空全部 / 恢复默认 / 跳转时同时选中修饰键 / 取消选区键）
/// - 分组命令列表（受当前语言能力自动裁剪）：左点击执行命令，右点击快捷键徽章就地录制/清除。
fn draw_quick_keymap_sidebar(
    ui: &mut Ui<'_>,
    app: &mut EditorApp,
    pending_action: &mut Option<Action>,
) {
    let t = ui.theme();
    let caps = app.editor.capabilities();

    ui.column().w(292.0).h_fill().gap(6).children(|ui| {
        // ---- 通用控制区 ----
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text("通用控制").text_sm().muted();
            ui.spacer();
            if ui.button("清空全部").outline().small().clicked() {
                app.keymap.clear_all();
                app.editor.status = String::from("已清空全部快捷键");
                app.refocus_editor = true;
            }
            if ui.button("恢复默认").outline().small().clicked() {
                app.keymap.reset_to_defaults();
                app.editor.status = String::from("已恢复默认快捷键");
                app.refocus_editor = true;
            }
        });

        // 跳转时同时选中修饰键配置。
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text("跳转时同时选中").text_sm();
            ui.spacer();
            let mut cur_mod = app.keymap.selection_modifier;
            let mod_options: Vec<(Option<SelectionModifier>, &'static str)> = SelectionModifier::ALL
                .iter()
                .map(|&m| (m, m.map(SelectionModifier::label).unwrap_or("无（关闭）")))
                .collect();
            if ui.select(&mut cur_mod, &mod_options).small().w(128).changed() {
                app.keymap.set_selection_modifier(cur_mod);
                app.refocus_editor = true;
            }
        });

        // 取消选区/多光标单行。
        draw_sidebar_command_row(
            ui,
            app,
            Action::CollapseToSingleCursor,
            caps,
            t.muted,
            pending_action,
        );

        ui.separator();

        // ---- 其余分组命令列表 ----
        ui.scroll().w_fill().h_fill().gap(2).pr(4).children(|ui| {
            for &group in CommandGroup::SIDEBAR_GROUPS {
                let enabled_actions: Vec<Action> = Action::ALL
                    .iter()
                    .copied()
                    .filter(|a| a.group() == group && a.is_enabled(caps))
                    .collect();
                if enabled_actions.is_empty() {
                    continue;
                }

                ui.row().pt(6).pb(2).children(|ui| {
                    ui.text(group.display_title(caps)).text_sm().muted();
                });

                for action in enabled_actions {
                    draw_sidebar_command_row(ui, app, action, caps, t.muted, pending_action);
                }
            }
        });
    });
}

fn draw_sidebar_command_row(
    ui: &mut Ui<'_>,
    app: &mut EditorApp,
    action: Action,
    caps: LanguageCapabilities,
    hover_bg: Color,
    pending_action: &mut Option<Action>,
) {
    let idx = action.index();
    let is_recording = app.keymap.recording == Some(idx);
    let binding = app.keymap.get_at(idx);
    let conflicts = app.keymap.conflicts_for(action, caps);
    let label = action.display_label(caps);

    ui.row()
        .w_fill()
        .px(4)
        .py(2)
        .gap(4)
        .items_center()
        .rounded_sm()
        .children(|ui| {
            let (_, title_resp) = ui
                .row()
                .fill()
                .px(6)
                .py(4)
                .rounded_sm()
                .hover(|s| s.bg(hover_bg))
                .children_with_response(|ui| {
                    ui.text(label).text_sm();
                });
            if title_resp.hovered() {
                ui.set_cursor(CursorIcon::Pointer);
            }
            if title_resp.clicked() {
                *pending_action = Some(action);
            }

            if !conflicts.is_empty() {
                let conflict_names: Vec<&str> =
                    conflicts.iter().map(|c| c.display_label(caps)).collect();
                ui.badge("⚠")
                    .warning()
                    .tooltip(format!("与 {} 冲突", conflict_names.join("、")));
            }

            if is_recording {
                if ui.button("请按键…").primary().small().clicked() {
                    app.keymap.recording = None;
                }
                if ui.button("✕").outline().small().clicked() {
                    app.keymap.recording = None;
                    app.keymap.set_at(idx, None);
                    app.editor.status = format!("已清除 {label}");
                }
            } else {
                let key_label = binding
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| String::from("-"));
                if ui
                    .button(&key_label)
                    .outline()
                    .small()
                    .tooltip(if binding.is_some() {
                        "点击录制新快捷键"
                    } else {
                        "点击录制快捷键"
                    })
                    .clicked()
                {
                    app.keymap.recording = Some(idx);
                    app.editor.status = format!("请为「{label}」按下新快捷键…");
                }
            }
        });
}

/// 绘制快捷键完整设置模态弹窗：33 条分组列表、实时冲突检测、点击录制、清除、清空全部与恢复默认。
fn draw_keymap_modal(ui: &mut Ui<'_>, app: &mut EditorApp) {
    let t = ui.theme();
    let caps = app.editor.capabilities();

    let (_, scrim_resp) = ui
        .overlay(Place::Fill)
        .fill()
        .bg(t.scrim)
        .children_with_response(|_| {});
    if scrim_resp.clicked() && app.keymap.recording.is_none() {
        app.show_keymap_modal = false;
        app.refocus_editor = true;
        ui.request_repaint();
        return;
    }

    ui.overlay(Place::Center)
        .w(720.0)
        .h(580.0)
        .p(20)
        .gap(12)
        .bg_surface()
        .bordered()
        .rounded_lg()
        .shadow(32, 12, t.shadow)
        .children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.heading("快捷键设置（33 条 IDEA 规范）");
                ui.spacer();
                if ui.button("清空全部").outline().clicked() {
                    app.keymap.clear_all();
                    app.editor.status = String::from("已清空全部快捷键");
                    ui.request_repaint();
                }
                if ui.button("恢复默认").outline().clicked() {
                    app.keymap.reset_to_defaults();
                    app.editor.status = String::from("已恢复默认快捷键");
                    ui.request_repaint();
                }
                if ui.button("完成").primary().clicked() {
                    app.keymap.recording = None;
                    app.show_keymap_modal = false;
                    app.refocus_editor = true;
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("跳转时同时选中修饰键：").text_sm();
                let mut cur_mod = app.keymap.selection_modifier;
                let mod_options: Vec<(Option<SelectionModifier>, &'static str)> =
                    SelectionModifier::ALL
                        .iter()
                        .map(|&m| (m, m.map(SelectionModifier::label).unwrap_or("无（关闭）")))
                        .collect();
                if ui.select(&mut cur_mod, &mod_options).small().w(140).changed() {
                    app.keymap.set_selection_modifier(cur_mod);
                }
                ui.spacer();
                ui.text(format!("当前模式：{}", app.editor.ast.lang.label()))
                    .text_sm()
                    .muted();
            });

            ui.separator();

            ui.scroll().w_fill().h_fill().gap(4).pr(4).children(|ui| {
                for &group in CommandGroup::ALL {
                    ui.row().pt(8).pb(4).children(|ui| {
                        ui.text(group.display_title(caps)).text_sm().muted();
                    });

                    for (idx, &action) in Action::ALL
                        .iter()
                        .enumerate()
                        .filter(|(_, a)| a.group() == group)
                    {
                        let binding = app.keymap.get_at(idx);
                        let conflicts = app.keymap.conflicts_for(action, caps);
                        let is_recording = app.keymap.recording == Some(idx);
                        let enabled = action.is_enabled(caps);

                        ui.row()
                            .w_fill()
                            .px(8)
                            .py(5)
                            .gap(8)
                            .items_center()
                            .rounded_sm()
                            .children(|ui| {
                                let label = action.display_label(caps);
                                if enabled {
                                    ui.text(label).w(168.0);
                                } else {
                                    ui.text(format!("{label}（当前模式禁用）"))
                                        .muted()
                                        .w(168.0);
                                }

                                if !conflicts.is_empty() {
                                    let names: Vec<&str> = conflicts
                                        .iter()
                                        .map(|c| c.display_label(caps))
                                        .collect();
                                    ui.badge("冲突").warning();
                                    ui.text(names.join("、")).text_sm().muted();
                                }

                                ui.spacer();

                                if is_recording {
                                    ui.badge("请按下组合键…").primary();
                                } else if let Some(s) = binding {
                                    ui.badge(s.to_string());
                                } else {
                                    ui.badge("未设置");
                                }

                                let btn_label = if is_recording {
                                    "取消"
                                } else if binding.is_none() {
                                    "录制"
                                } else {
                                    "修改"
                                };
                                if ui.button(btn_label).outline().w(60.0).clicked() {
                                    if is_recording {
                                        app.keymap.recording = None;
                                    } else {
                                        app.keymap.recording = Some(idx);
                                        app.editor.status = format!("请为 {label} 按下新快捷键…");
                                    }
                                    ui.request_repaint();
                                }

                                if ui
                                    .button("清除")
                                    .outline()
                                    .w(56.0)
                                    .disabled(binding.is_none())
                                    .clicked()
                                {
                                    if is_recording {
                                        app.keymap.recording = None;
                                    }
                                    app.keymap.set_at(idx, None);
                                    app.editor.status = format!("已清除 {label}");
                                    ui.request_repaint();
                                }
                            });
                    }
                }
            });
        });
}

fn outline_kind_label(kind: OutlineItemKind) -> &'static str {
    match kind {
        OutlineItemKind::Interface => "interface",
        OutlineItemKind::Class => "class",
        OutlineItemKind::Struct => "struct",
        OutlineItemKind::Enum => "enum",
        OutlineItemKind::Trait => "trait",
        OutlineItemKind::Function => "function",
        OutlineItemKind::Method => "method",
        OutlineItemKind::Property => "property",
        OutlineItemKind::Variable => "variable",
        OutlineItemKind::Heading => "heading",
        OutlineItemKind::Module => "module",
    }
}

/// 自绘编辑区画布：当前行高亮、多选区、同词/搜索/括号底色、语法着色、多光标、IME 组合态与行号栏。
fn draw_editor(p: &mut cpui::Painter<'_>, app: &mut EditorApp) {
    let font = Font::mono(FONT_SIZE);
    let (w, h) = p.size();
    app.editor_size = (w, h);

    let theme = *p.theme();
    let bg = theme.surface;
    let fg = theme.foreground;
    let sel = theme.selection;
    let accent = theme.accent;

    p.rect(Rect::new(0.0, 0.0, w, h), bg);

    let editor = &app.editor;
    let text = &editor.text;
    let scroll_y = app.scroll_y;
    let scroll_x = app.scroll_x;
    let main_row = editor.position_of(editor.main_cursor().head).0;

    // 收集该帧需要渲染的全部背景高亮区间（按图层优先级叠加）。
    let mut bg_ranges: Vec<(std::ops::Range<usize>, Color)> = Vec::new();
    for r in &editor.occurrence_ranges {
        bg_ranges.push((
            r.clone(),
            Color {
                r: 0.95,
                g: 0.78,
                b: 0.18,
                a: 0.24,
            },
        ));
    }
    for (idx, r) in editor.find.matches.iter().enumerate() {
        let alpha = if editor.find.active_index == Some(idx) {
            0.55
        } else {
            0.26
        };
        bg_ranges.push((
            r.clone(),
            Color {
                r: 0.96,
                g: 0.56,
                b: 0.16,
                a: alpha,
            },
        ));
    }
    for r in &editor.bracket_highlights {
        bg_ranges.push((
            r.clone(),
            Color {
                r: 0.18,
                g: 0.74,
                b: 0.72,
                a: 0.34,
            },
        ));
    }
    for c in &editor.cursors {
        let r = c.range();
        if !r.is_empty() {
            bg_ranges.push((r, with_alpha(sel, 0.50)));
        }
    }

    let line_count = editor.line_count();
    let mut line_start = 0usize;
    let mut max_w: f32 = 0.0;
    let code_origin_x = GUTTER_W + PAD_X - scroll_x;

    // 第一遍：绘制当前行高亮、文本背景高亮、语法着色文本与多光标。
    for row in 0..line_count {
        let line_end = text[line_start..]
            .find('\n')
            .map(|i| line_start + i)
            .unwrap_or(text.len());
        let line_w = p.measure(font, &text[line_start..line_end]);
        if line_w > max_w {
            max_w = line_w;
        }

        let y = PAD_Y + row as f32 * LINE_H - scroll_y;
        let visible = y + LINE_H >= 0.0 && y <= h;
        if visible {
            if row == main_row {
                p.rect(
                    Rect::new(GUTTER_W, y, (w - GUTTER_W).max(0.0), LINE_H),
                    with_alpha(theme.muted, 0.55),
                );
            }

            for (r, color) in &bg_ranges {
                if r.start < line_end && r.end > line_start {
                    let s = r.start.max(line_start);
                    let e = r.end.min(line_end);
                    let x0 = code_origin_x + p.measure(font, &text[line_start..s]);
                    let x1 = code_origin_x + p.measure(font, &text[line_start..e]);
                    p.rect(Rect::new(x0, y, (x1 - x0).max(2.0), LINE_H), *color);
                }
            }

            let mut cursor = line_start;
            for span in app
                .spans
                .iter()
                .filter(|s| s.end > line_start && s.start < line_end)
            {
                let span_start = span.start.max(line_start);
                let span_end = span.end.min(line_end);
                if span_start > cursor {
                    let piece = &text[cursor..span_start];
                    let x = code_origin_x + p.measure(font, &text[line_start..cursor]);
                    p.text(font, (x, y + 2.0), piece, fg);
                }
                if span_start < span_end {
                    let piece = &text[span_start..span_end];
                    let x = code_origin_x + p.measure(font, &text[line_start..span_start]);
                    p.text(font, (x, y + 2.0), piece, span.color);
                    cursor = span_end;
                }
            }
            if cursor < line_end {
                let piece = &text[cursor..line_end];
                let x = code_origin_x + p.measure(font, &text[line_start..cursor]);
                p.text(font, (x, y + 2.0), piece, fg);
            }

            for (idx, c) in editor.cursors.iter().enumerate() {
                if c.head >= line_start && c.head <= line_end {
                    let x = code_origin_x + p.measure(font, &text[line_start..c.head]);
                    let caret_col = if idx == 0 { accent } else { caret_color(fg) };
                    p.rect(Rect::new(x, y + 1.0, 2.0, LINE_H - 2.0), caret_col);
                }
            }
        }

        line_start = (line_end + 1).min(text.len());
    }
    app.max_line_width = max_w;

    // 绘制中文输入法组合态文本（preedit）并上报输入法候选框位置。
    let main_head = editor.main_cursor().head;
    let ls = editor.line_start_index(main_row);
    let caret_x = code_origin_x + p.measure(font, &text[ls..main_head.min(text.len())]);
    let caret_y = PAD_Y + main_row as f32 * LINE_H - scroll_y;

    let mut ime_caret_x = caret_x;
    let ime_info = p
        .ime()
        .map(|ime| (ime.preedit().to_string(), ime.preedit_cursor()));
    if let Some((preedit, preedit_cursor)) = ime_info
        && !preedit.is_empty()
    {
        let pw = p.measure(font, &preedit);
        p.rect(
            Rect::new(caret_x, caret_y, pw.max(4.0), LINE_H),
            with_alpha(theme.muted, 0.9),
        );
        p.text(font, (caret_x, caret_y + 2.0), &preedit, fg);
        p.line(
            (caret_x, caret_y + LINE_H - 2.0),
            (caret_x + pw, caret_y + LINE_H - 2.0),
            1.5,
            accent,
        );
        let before = match preedit_cursor {
            Some(r) => &preedit[..r.end],
            None => preedit.as_str(),
        };
        ime_caret_x = caret_x + p.measure(font, before);
    }
    p.ime_caret(Rect::new(ime_caret_x, caret_y, 2.0, LINE_H));

    // 第二遍：绘制不透明行号栏，确保横向滚动时代码不会盖住行号。
    let gutter_bg = mix_color(bg, theme.muted, 0.35);
    p.rect(Rect::new(0.0, 0.0, GUTTER_W, h), gutter_bg);
    p.rect(Rect::new(GUTTER_W - 1.0, 0.0, 1.0, h), theme.border);
    for row in 0..line_count {
        let y = PAD_Y + row as f32 * LINE_H - scroll_y;
        if y + LINE_H < 0.0 {
            continue;
        }
        if y > h {
            break;
        }
        let num = (row + 1).to_string();
        let num_w = p.measure(font, &num);
        let num_color = if row == main_row {
            fg
        } else {
            theme.muted_foreground
        };
        p.text(font, (GUTTER_W - num_w - 10.0, y + 2.0), &num, num_color);
    }

    // 绘制右侧垂直滚动条滑块。
    if let Some((thumb_top, thumb_len, _)) = scrollbar_geometry(line_count, (w, h), scroll_y) {
        p.rounded(
            Rect::new(w - 9.0, thumb_top, 5.0, thumb_len),
            2.5,
            with_alpha(fg, 0.28),
        );
    }
}

fn scrollbar_geometry(
    line_count: usize,
    editor_size: (f32, f32),
    scroll_y: f32,
) -> Option<(f32, f32, f32)> {
    let (w, h) = editor_size;
    let content_h = line_count as f32 * LINE_H + PAD_Y * 2.0;
    if content_h <= h || h <= 16.0 || w <= 20.0 {
        return None;
    }
    let track_h = h - 8.0;
    let thumb_len = (track_h * h / content_h).max(24.0).min(track_h);
    let max_scroll = (content_h - h).max(1.0);
    let top = 4.0 + (track_h - thumb_len) * (scroll_y / max_scroll).clamp(0.0, 1.0);
    Some((top, thumb_len, track_h))
}

fn with_alpha(c: Color, a: f32) -> Color {
    Color {
        r: c.r,
        g: c.g,
        b: c.b,
        a,
    }
}

fn mix_color(a: Color, b: Color, t: f32) -> Color {
    let k = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * k,
        g: a.g + (b.g - a.g) * k,
        b: a.b + (b.b - a.b) * k,
        a: 1.0,
    }
}

fn caret_color(fg: Color) -> Color {
    Color {
        r: fg.r,
        g: fg.g,
        b: fg.b,
        a: 0.9,
    }
}

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("cpui IDEA 风格代码编辑器").size(1340, 820);
    cpui::run(options, EditorApp::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Context, Offscreen, Theme};

    #[test]
    fn offscreen_renders_all_overlays_languages_and_modal_without_panic() {
        let mut target = Offscreen::new(1340.0, 820.0, 1.0).unwrap();
        let mut app = EditorApp::default();

        // 浅色主题渲染两帧。
        let mut ctx_light = Context::new(Theme::light());
        ctx_light.frame(&mut target, &mut app);
        ctx_light.frame(&mut target, &mut app);

        // 切换到 TypeScript，打开查找替换栏 + 多光标 + AST 扩选，在深色主题下渲染。
        app.editor.switch_language(Lang::TypeScript);
        app.editor.apply(Action::CloneCaretBelow, false);
        app.editor.open_search(true);
        app.editor.find.query = String::from("item");
        app.editor.on_find_query_changed();
        let mut ctx_dark = Context::new(Theme::dark());
        ctx_dark.frame(&mut target, &mut app);
        ctx_dark.frame(&mut target, &mut app);

        // 渲染 GotoLineBar。
        app.editor.open_goto_line();
        ctx_dark.frame(&mut target, &mut app);

        // 渲染 OutlinePopover（含过滤与活跃项）。
        app.editor.toggle_outline();
        ctx_dark.frame(&mut target, &mut app);

        // 切换到纯文本模式验证能力裁剪后渲染无异常。
        app.editor.switch_language(Lang::PlainText);
        ctx_dark.frame(&mut target, &mut app);

        // 打开快捷键设置弹窗并进入录制状态渲染。
        app.show_keymap_modal = true;
        app.keymap.recording = Some(0);
        ctx_dark.frame(&mut target, &mut app);

        let snap = target.snapshot();
        assert_eq!((snap.width, snap.height), (1340, 820));
    }
}
