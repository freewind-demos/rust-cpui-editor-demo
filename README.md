# rust-cpui-editor-demo

基于 [cpui](https://github.com/DEEIX-AI/cpui) 0.1.4 的代码编辑器 demo：自绘编辑内核，全部编辑操作绑定到可录制、可清除、可修改的快捷键，带语法高亮与 AST 选区。

## 运行

```bash
cargo run
```

首次编译会下载 cpui、tree-sitter、syntect 等依赖，需要联网。要求 Rust 1.90+（本机 1.96.1 已验证）。

## 为什么自绘

cpui 0.1.4 的内置 `textarea` 只暴露 placeholder / width / multiline / password / read_only 等修饰，不公开键盘事件、光标位置、选区与多光标（其 `edit.rs` 里的 Cursor/选区是 `pub(crate)`）。因此编辑器内核基于 `ui.canvas(...).ime()` 自绘：canvas 负责逐段绘制文本与高亮，`ime()` 接收键盘输入与输入法，键盘状态从 `ui.input().shortcuts` 读取。

## 已实现的功能

| 分组 | 能力 |
| --- | --- |
| 基础编辑 | 键盘输入（含中文输入法）、退格、前向删除、换行、缩进、撤销/重做、复制/剪切/粘贴、全选；鼠标点击与拖拽定位选区 |
| 语法高亮 | syntect 5.3.0，`base16-ocean.dark` 主题 |
| 光标移动 | 行首/行尾/文件头/文件尾、左右上下、前一词/后一词（可连续跳） |
| 行操作 | 删行、复制行、光标处拆行、合并相邻行、上方/下方插入行、与上行/下行交换 |
| 同词高亮 | 选中词或光标下的词后，全文相同词一起高亮 |
| AST 选区 | tree-sitter 0.27.2，沿语法树逐级扩大/缩减选区（词 → 节点 → 外层节点） |
| 多光标 | 上/下方加列光标、选中所有同名、保留主光标；多光标同时编辑 |
| IDEA 行扩缩 | 固定选区首端，只移动末端，向下扩一行 / 向上收一行，不累加第三个点 |
| 括号跳转 | 跳到前一个括号、跳到配对括号 |
| 查找替换 | 查找、查找下一个、替换、替换全部（命中全文高亮） |
| 快捷键面板 | 每个操作可录制新键、清除绑定、直接改文本自动生效，全局作用于编辑器 |

## 默认快捷键

`mod` 在 macOS 是 Command，其它平台是 Ctrl。

| 操作 | 默认键 | 操作 | 默认键 |
| --- | --- | --- | --- |
| 退格/前向删除/换行/缩进 | Backspace / Delete / Enter / mod-T | 撤销/重做 | mod-Z / mod-shift-Z |
| 复制/剪切/粘贴/全选 | mod-C / mod-X / mod-V / mod-A | 左右上下 | 方向键 |
| 行首/行尾 | Home / End | 文件头/文件尾 | mod-Home / mod-End |
| 前一词/后一词 | mod-← / mod-→ | 删行 | mod-shift-D |
| 复制当前行 | mod-D | 光标处拆行 | mod-Enter |
| 合并相邻行 | mod-J | 上方/下方插入行 | mod-shift-Enter / mod-O |
| 与上行/下行交换 | mod-alt-↑ / mod-alt-↓ | 高亮同词 | mod-H |
| AST 扩大/缩减 | mod-] / mod-[ | 上/下方加光标 | mod-shift-alt-↑ / mod-shift-↓ |
| 选中所有同名 | mod-shift-G | 保留主光标 | Escape |
| 选区向下扩/向上收 | mod-shift-E / mod-E | 前一个括号 | mod-alt-P |
| 配对括号 | F2 | 查找 | mod-F |
| 查找下一个 | F3 | 替换 / 替换全部 | mod-R / mod-shift-R |
| 快捷键面板 | F1 | | |

所有绑定都可在快捷键面板里改。注意个别默认键位可能与编辑器输入习惯冲突（例如 mod-D 复制当前行），以面板实际显示为准，按需自行调整。

Tab 是 cpui 的全局焦点切换键，自绘编辑区无法独占它，因此「插入缩进」默认绑到 mod-T。若把某操作重新录制成裸 Tab，按 Tab 会同时切换焦点，不建议这样做。

## 语言支持

- **语法高亮**（syntect）：Rust、JavaScript、TypeScript、Python。
- **AST 选区**（tree-sitter）：Rust、JavaScript、TypeScript、Python，按语言加载对应 grammar。

顶部工具栏的「语言: xxx」按钮循环切换。其余语言未接入，README 不作支持承诺。

## 快捷键配置

运行时内存配置，录制 / 清除 / 修改后立即生效；**不做持久化**，退出进程后恢复默认。需要长期保存可自行加序列化。

录制时按 Escape 取消；录制状态下会忽略无修饰的纯字符键（那是文本输入），请按带修饰的组合键或功能键来录制。

## 目录结构

- `src/main.rs`：App 入口、UI 组装、事件分发、canvas 自绘
- `src/editor.rs`：文本缓冲、光标/选区/多光标、全部编辑操作、撤销栈
- `src/ast.rs`：tree-sitter 语言切换与 AST 选区扩大/缩减
- `src/highlight.rs`：syntect 着色切片
- `src/keymap.rs`：动作枚举与可配置快捷键表
