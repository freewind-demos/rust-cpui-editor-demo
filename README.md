# rust-cpui-editor-demo

## 简介

基于 `cpui 0.1.4 + tree-sitter + tree-sitter-highlight + syntect` 实现的 IntelliJ IDEA 风格 Rust 桌面代码编辑器 Demo。

本工程与最新 React 版 IDEA 风格编辑器及 `keyshorts/spec` 规范全面对齐：围绕 `ui.canvas(...).ime()` 自绘多光标编辑内核，完整实现 **33 条** IDEA 快捷键命令、4 条可逆导航栈（列光标 / AST 扩缩 / 外层括号 / 逐个匹配项）、多语言 Tree-sitter 真实语法树解析（高亮、结构化大纲 Outline、AST 扩选、非代码跳过括号匹配与保留注释格式化）、语言能力裁剪（纯文本模式自动屏蔽注释/大纲/格式化），以及内嵌 GotoLine、带选项查找替换栏、大纲过滤弹窗和可就地录制/冲突检测/持久化的快捷键设置面板。

## 快速开始

### 环境要求

- Rust 1.90+（需联网下载 `cpui`、`tree-sitter`、`tree-sitter-highlight`、`syntect` 等依赖）

### 运行

```bash
cd rust-cpui-editor-demo
cargo test
cargo run --release
```

## 注意事项

- 因为 `cpui 0.1.4` 内置 `textarea` 不暴露多光标、选区与语法着色能力，编辑区基于 `ui.canvas(...).ime()` 自绘并接入系统剪贴板与中文输入法组合态（`preedit`）。
- 中文等输入法处于组合态（`preedit` 非空）时自动放行按键，不劫持候选词确认。
- `Tab` 在 `cpui` 中固定用于全局焦点切换（由 `Context::move_focus()` 在每帧末尾消费），因此基础缩进/反缩进提供 `⌘T` / `⇧⌘T`。
- 其余 33 条 IDEA 命令均可在右侧快捷键面板就地录制，或在顶部「快捷键」弹窗中录制、清除、清空全部、修改「跳转时同时选中」修饰键及恢复默认，配置自动保存到 `~/.config/rust-cpui-editor-demo/keymap_v2.txt`。
- 切换到「纯文本」模式时，会自动裁剪注释（`⌘/`）、大纲（`⌘F12` / `⌃↑` / `⌃↓`）与格式化（`⌥⌘L`），不再拦截对应快捷键。

## 教程

1. **核心模块分工**
   - `src/ast.rs`：基于 `tree-sitter` 支持 Rust / TypeScript(TSX) / JavaScript / Python / Go / Markdown / 纯文本，提供语言能力集 `LanguageCapabilities`、大纲提取（过滤 Markdown 围栏代码块内伪标题）、AST 逐层扩选、忽略注释/字符串的括号匹配以及保留注释的结构化格式化。
   - `src/highlight.rs`：基于 `tree-sitter-highlight`（支持 TSX 与 Markdown 内联/围栏代码注入）提供 IntelliJ Light / Darcula 双套主题着色，并用 `syntect` 作为兜底。
   - `src/keymap.rs`：33 条 IDEA 命令清单与分组、能力裁剪、可配置 `SelectionModifier`（Shift/Ctrl/Alt/Cmd/关闭）、精确匹配优先规则、冲突检测与持久化。
   - `src/editor.rs`：纯状态机编辑内核，负责多光标规范化、IDEA Smart Home、全量行编辑、智能行注释、4 条可逆栈、GotoLine、大纲前后跳转、全篇同词高亮与支持大小写/全词匹配的查找替换。
   - `src/sample.rs`：7 种模式开箱演示源码。
   - `src/main.rs`：顶部状态与语言选择栏、内嵌 `GotoLineBar` 与 `SearchBar`、`Outline` 过滤跳转浮层、自绘编辑区画布（滚轮/滚动条、`Alt+Click` 增减光标、双击选词、拖拽选区、IME 组合态）以及右侧可就地录制快捷键面板与完整设置弹窗。

2. **关键设计原理**
   - **4 条可逆交互栈**：列光标 `ColumnCaretAnchor`、AST 扩缩 `selection_history`、外层左括号 `bracket_history`（`⌘[` 压栈、`⇧⌘[` 出栈）与逐个选中匹配 `occurrence_history`（`⌃G` 压栈、`⌃⇧G` 出栈）各自独立维护并在普通移动/编辑后自动清理。
   - **精确匹配优先于跳转扩选**：匹配按键时优先检查精确绑定（如 `⇧⌘[` 优先命中「内收左括号」），未命中再按当前配置的「跳转时同时选中」修饰键剥离匹配导航/括号跳转命令（如 `⇧⌘]` 命中「跳到匹配括号」并扩展选区）。
   - **跳过非代码区域的括号与格式化**：先遍历 Tree-sitter 语法树收集注释与字符串区间（保留模板字符串和 f-string 插值表达式内的代码，并解析 Markdown 围栏代码子块），随后再执行括号匹配、外层括号回扫与结构化缩进格式化。
