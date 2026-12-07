//! cpui 快捷键代码编辑器 demo。
//!
//! 用 `ui.canvas(...).ime()` 自绘编辑内核（cpui 的 textarea 不暴露光标/选区/多光标），
//! 全部编辑操作绑定到可录制、可清除、可修改的快捷键；语法高亮用 syntect，
//! AST 选区用 tree-sitter。支持 Rust / JavaScript / TypeScript / Python。

mod ast;
mod editor;
mod highlight;
mod keymap;

use cpui::{App, Color, Font, Key, KeyCode, Mods, Options, Rect, Shortcut, Sizing, Ui};
use keymap::{Action, Keymap};

use ast::Lang;
use editor::Editor;
use highlight::Highlighter;

const FONT_SIZE: f32 = 15.0;
const LINE_H: f32 = 21.0;
const GUTTER_W: f32 = 52.0;
const PAD: f32 = 12.0;

struct EditorApp {
    editor: Editor,
    keymap: Keymap,
    highlighter: Highlighter,
    /// 缓存的高亮片段（文本或语言变化时重算）。
    spans: Vec<highlight::Span>,
    span_key: (String, Lang),
    /// 是否显示快捷键面板。
    show_keymap: bool,
    /// 面板里每个动作当前输入的快捷键文本（手动修改用）。
    binding_texts: Vec<String>,
    /// 是否显示查找替换栏。
    show_find: bool,
    /// 等宽字体单个字符宽度（绘制时测量，命中测试用）。
    char_width: f32,
    /// 首次聚焦标记。
    first_frame: bool,
}

impl Default for EditorApp {
    fn default() -> Self {
        let mut app = EditorApp {
            editor: Editor::default(),
            keymap: Keymap::default(),
            highlighter: Highlighter::new(),
            spans: Vec::new(),
            span_key: (String::new(), Lang::Rust),
            show_keymap: false,
            binding_texts: Vec::new(),
            show_find: false,
            char_width: 9.0,
            first_frame: true,
        };
        app.binding_texts = Action::ALL
            .iter()
            .map(|a| {
                app.keymap
                    .get(*a)
                    .and_then(|s| s.to_text())
                    .unwrap_or_default()
            })
            .collect();
        app.editor.refresh_derived();
        app
    }
}

impl EditorApp {
    fn ensure_spans(&mut self) {
        let key = (self.editor.text.clone(), self.editor.ast.lang);
        if key != self.span_key {
            self.spans = self.highlighter.highlight(&self.editor.text, self.editor.ast.lang);
            self.span_key = key;
        }
    }

    /// 录制模式下，用按下的第一个可用快捷键覆盖当前动作。
    fn handle_recording(&mut self, shortcuts: &[Shortcut]) -> bool {
        let Some(idx) = self.keymap.recording else {
            return false;
        };
        // Escape 取消录制。
        if shortcuts.iter().any(|s| *s == Shortcut::new(Key::Escape)) {
            self.keymap.recording = None;
            self.editor.status = "取消录制".into();
            return true;
        }
        // 录制时忽略无修饰的纯字符（那是文本输入，不是快捷键）。
        let candidate = shortcuts.iter().find(|s| {
            !(matches!(s.key, KeyCode::Char(_)) && s.mods == Mods::default())
        });
        if let Some(&s) = candidate {
            let action = Action::ALL[idx];
            self.keymap.set_at(idx, Some(s));
            self.binding_texts[idx] = s.to_text().unwrap_or_else(|| s.to_string());
            self.keymap.recording = None;
            self.editor.status = format!("已为 {} 录制 {}", action.label(), s);
        }
        true
    }

    /// 分发一帧的快捷键。
    fn handle_shortcuts(&mut self, shortcuts: &[Shortcut], shift: bool) {
        for &s in shortcuts {
            if let Some(action) = self.keymap.action_for(s) {
                match action {
                    Action::ToggleKeymap => {
                        self.show_keymap = !self.show_keymap;
                        self.editor.status = if self.show_keymap {
                            "显示快捷键面板".into()
                        } else {
                            "隐藏快捷键面板".into()
                        };
                    }
                    Action::Find => {
                        self.show_find = true;
                        self.editor.status = "在查找框输入".into();
                    }
                    other => self.editor.apply(other, shift),
                }
            }
        }
    }
}

impl App for EditorApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.ensure_spans();

        // 顶部工具栏：语言切换 + 快捷键面板开关 + 状态。
        ui.row().w_fill().gap(10).children(|ui| {
            let lang = self.editor.ast.lang;
            if ui.button(format!("语言: {}", lang.label())).clicked() {
                let next = lang.next();
                self.editor.ast.set_lang(next);
                self.editor.refresh_derived();
                self.editor.status = format!("切换到 {}", next.label());
            }
            if ui.button("查找替换").clicked() {
                self.show_find = !self.show_find;
            }
            if ui.button(if self.show_keymap { "隐藏快捷键" } else { "快捷键面板" }).clicked() {
                self.show_keymap = !self.show_keymap;
            }
            ui.text(&self.editor.status).muted();
        });

        // 主体：编辑区 + 可选快捷键面板。
        let (editor_resp, panel_actions) = ui
            .row()
            .w_fill()
            .h_fill()
            .gap(8)
            .children(|ui| {
                // ---- 编辑区 ----
                let resp = ui
                    .canvas(Sizing::FILL, Sizing::FILL)
                    .ime()
                    .keys(&[
                        Key::Backspace,
                        Key::Delete,
                        Key::Enter,
                        Key::Tab,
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
                    });
                let panel = if self.show_keymap {
                    draw_keymap_panel(ui, self)
                } else {
                    Vec::new()
                };
                (resp, panel)
            });

        // 查找替换栏。
        if self.show_find {
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("查找");
                let q = ui.text_input(&mut self.editor.find.query).w(240).response();
                if q.changed() {
                    self.editor.on_find_query_changed();
                }
                let r = ui.text_input(&mut self.editor.find.replacement).w(200).response();
                ui.text("替换为");
                let _ = (q, r);
            });
        }

        // ---- 事件处理（在 paint 之后，避免与绘制的不可变借用冲突）----
        let shortcuts: Vec<Shortcut> = ui.input().shortcuts.clone();
        let shift = ui.input().shift;

        // 首次自动聚焦编辑区。
        if self.first_frame {
            ui.focus(&editor_resp);
            self.first_frame = false;
        }

        // 处理面板按钮结果。
        for act in panel_actions {
            match act {
                PanelAction::Record(idx) => {
                    self.keymap.recording = Some(idx);
                    self.editor.status = "请按下新的快捷键…".into();
                }
                PanelAction::Clear(idx) => {
                    self.keymap.set_at(idx, None);
                    self.binding_texts[idx].clear();
                    self.editor.status = format!("已清除 {}", Action::ALL[idx].label());
                }
            }
        }

        // 录制优先：录制时不再把按键当编辑操作。
        if self.handle_recording(&shortcuts) {
            ui.request_repaint();
            return;
        }

        // 鼠标点击 / 拖拽定位光标（仅落在编辑区内时）。
        let editor_focused = editor_resp.focused();
        if let Some((px, py)) = ui.pointer() {
            let rect = editor_resp.rect();
            if px >= rect.x && px <= rect.x + rect.w && py >= rect.y && py <= rect.y + rect.h {
                let local_x = px - rect.x;
                let local_y = py - rect.y;
                let line = (local_y / LINE_H) as usize + self.editor.scroll_line;
                let col = ((local_x - GUTTER_W - PAD) / self.char_width).max(0.0) as usize;
                if ui.input().pressed {
                    self.editor.click_at(line, col, shift);
                } else if ui.input().down {
                    self.editor.click_at(line, col, true);
                }
            }
        }

        // 普通字符输入走 IME（cpui 只把无修饰的字符放进 text，且 ime_on 内部已校验焦点）。
        if let Some(ime) = ui.ime_on(&editor_resp) {
            // 一次 IME 提交（含中文组合/粘贴）合并成一次插入，撤销粒度为整段而非逐字符。
            let text: String = ime.text().chars().filter(|&c| c != '\r').collect();
            if !text.is_empty() {
                self.editor.insert_text(&text);
            }
        }

        // 编辑快捷键只在编辑区聚焦时分发，避免退格/方向键误伤查找框与面板里的文本框。
        if editor_focused {
            self.handle_shortcuts(&shortcuts, shift);
        }
        ui.request_repaint();
    }
}

/// 面板按钮产生的动作。
enum PanelAction {
    Record(usize),
    Clear(usize),
}

fn draw_editor(p: &mut cpui::Painter<'_>, app: &mut EditorApp) {
    let font = Font::mono(FONT_SIZE);
    app.char_width = p.measure(font, "M");
    let (w, h) = p.size();
    let theme = p.theme();
    let bg = theme.surface;
    let fg = theme.foreground;
    let sel = theme.selection;

    p.rect(Rect::new(0.0, 0.0, w, h), bg);

    let editor = &app.editor;
    let text = &editor.text;
    let scroll = editor.scroll_line;

    // 背景高亮：选区、同名、查找命中、AST 当前节点。
    let mut ranges: Vec<(std::ops::Range<usize>, Color)> = Vec::new();
    let main_range = editor.main_range();
    if !main_range.is_empty() {
        ranges.push((main_range, with_alpha(sel, 0.45)));
    }
    for r in &editor.word_highlights {
        ranges.push((r.clone(), Color { r: 0.95, g: 0.75, b: 0.20, a: 0.30 }));
    }
    for r in &editor.find_matches {
        ranges.push((r.clone(), Color { r: 0.30, g: 0.65, b: 0.95, a: 0.40 }));
    }
    if let Some(r) = editor.ast.current_range() {
        ranges.push((r, Color { r: 0.40, g: 0.80, b: 0.50, a: 0.18 }));
    }

    // 逐行绘制。行数须与编辑内核一致（含末尾换行产生的空行），否则文件末尾光标不可见。
    let line_count = editor.line_count_pub();
    let mut line_start = 0usize;
    for row in 0..line_count {
        let y = row as f32 * LINE_H - scroll as f32 * LINE_H;
        if y + LINE_H < 0.0 {
            let nl = text[line_start..].find('\n').map(|i| line_start + i + 1).unwrap_or(text.len());
            line_start = nl;
            continue;
        }
        if y > h {
            break;
        }
        let line_end = text[line_start..]
            .find('\n')
            .map(|i| line_start + i)
            .unwrap_or(text.len());
        // 行号栏。
        let num = (row + 1).to_string();
        let num_w = p.measure(font, &num);
        p.text(font, (GUTTER_W - num_w - 8.0, y + 2.0), &num, muted(fg));

        // 该行范围的背景高亮（裁剪到本行）。
        for (r, color) in &ranges {
            if r.start < line_end && r.end > line_start {
                let s = r.start.max(line_start);
                let e = r.end.min(line_end);
                let x0 = GUTTER_W + PAD + p.measure(font, &text[line_start..s]);
                let x1 = GUTTER_W + PAD + p.measure(font, &text[line_start..e]);
                p.rect(Rect::new(x0, y, (x1 - x0).max(2.0), LINE_H), *color);
            }
        }

        // 语法高亮片段。
        let mut cursor = line_start;
        for span in app.spans.iter().filter(|s| s.start >= line_start && s.start < line_end) {
            if span.start > cursor {
                let piece = &text[cursor..span.start];
                p.text(font, (GUTTER_W + PAD + p.measure(font, &text[line_start..cursor]), y + 2.0), piece, fg);
            }
            let piece = &text[span.start..span.end.min(line_end)];
            p.text(
                font,
                (GUTTER_W + PAD + p.measure(font, &text[line_start..span.start]), y + 2.0),
                piece,
                span.color,
            );
            cursor = span.end.min(line_end);
        }
        if cursor < line_end {
            let piece = &text[cursor..line_end];
            p.text(font, (GUTTER_W + PAD + p.measure(font, &text[line_start..cursor]), y + 2.0), piece, fg);
        }

        // 多光标：每个光标画竖线。
        for c in &editor.cursors {
            if c.head >= line_start && c.head <= line_end {
                let x = GUTTER_W + PAD + p.measure(font, &text[line_start..c.head]);
                p.rect(Rect::new(x, y, 2.0, LINE_H), caret_color(fg));
            }
        }

        line_start = text[line_start..]
            .find('\n')
            .map(|i| line_start + i + 1)
            .unwrap_or(text.len());
    }

    // 行号栏分隔线。
    p.rect(Rect::new(GUTTER_W - 1.0, 0.0, 1.0, h), gutter_line(fg));

    // 告诉输入法光标位置（主光标）。
    let (row, col) = editor.position_of(editor.main_cursor().head);
    let head = editor.main_cursor().head;
    let ls = editor.line_start_index_pub(row);
    let x = GUTTER_W + PAD + p.measure(font, &text[ls..head.min(text.len())]);
    let caret_y = row as f32 * LINE_H - scroll as f32 * LINE_H;
    p.ime_caret(Rect::new(x, caret_y, 2.0, LINE_H));
    let _ = col;
}

fn draw_keymap_panel(ui: &mut Ui<'_>, app: &mut EditorApp) -> Vec<PanelAction> {
    let mut actions = Vec::new();
    ui.column().w(360.0).h_fill().gap(2).children(|ui| {
        ui.heading("快捷键设置");
        ui.text("录制 / 清除 / 直接修改文本后自动生效").muted();
        let recording_idx = app.keymap.recording;
        for (i, &action) in Action::ALL.iter().enumerate() {
            ui.row().w_fill().gap(4).children(|ui| {
                ui.text(action.label()).w(150.0);
                if recording_idx == Some(i) {
                    ui.text("[录制中…]").w(120.0);
                } else {
                    let changed = ui.text_input(&mut app.binding_texts[i]).w(120).response().changed();
                    if changed {
                        let txt = app.binding_texts[i].trim();
                        if txt.is_empty() {
                            app.keymap.set_at(i, None);
                        } else if let Some(s) = Shortcut::parse(txt) {
                            app.keymap.set_at(i, Some(s));
                            app.editor.status = format!("{} 改为 {}", action.label(), s);
                        }
                    }
                }
                if ui.button("录制").clicked() {
                    actions.push(PanelAction::Record(i));
                }
                if ui.button("清除").clicked() {
                    actions.push(PanelAction::Clear(i));
                }
            });
        }
    });
    actions
}

// ---- 颜色辅助 ----

fn with_alpha(c: Color, a: f32) -> Color {
    Color { r: c.r, g: c.g, b: c.b, a }
}

fn muted(c: Color) -> Color {
    Color { r: c.r * 0.55 + 0.2, g: c.g * 0.55 + 0.2, b: c.b * 0.55 + 0.2, a: 1.0 }
}

fn gutter_line(fg: Color) -> Color {
    with_alpha(muted(fg), 0.25)
}

fn caret_color(fg: Color) -> Color {
    Color { r: fg.r, g: fg.g, b: fg.b, a: 0.9 }
}

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("cpui 快捷键代码编辑器").size(1180, 760);
    cpui::run(options, EditorApp::default())
}
