//! 开箱演示代码集合：为 Rust / TypeScript / JavaScript / Python / Go / Markdown / 纯文本提供演示源码。

use crate::ast::Lang;

/// 返回指定语言的默认演示源码。
pub fn sample_for(lang: Lang) -> &'static str {
    match lang {
        Lang::Rust => RUST_SAMPLE,
        Lang::TypeScript => TS_SAMPLE,
        Lang::JavaScript => JS_SAMPLE,
        Lang::Python => PYTHON_SAMPLE,
        Lang::Go => GO_SAMPLE,
        Lang::Markdown => MARKDOWN_SAMPLE,
        Lang::PlainText => PLAIN_TEXT_SAMPLE,
    }
}

/// 判断文本是否等于任意内置示例代码（用于切换语言时决定是否同步切换示例）。
pub fn is_builtin_sample(text: &str) -> bool {
    [
        RUST_SAMPLE,
        TS_SAMPLE,
        JS_SAMPLE,
        PYTHON_SAMPLE,
        GO_SAMPLE,
        MARKDOWN_SAMPLE,
        PLAIN_TEXT_SAMPLE,
    ]
    .contains(&text)
}

/// Rust 默认示例：包含结构体、枚举、特征、方法、闭包、字符串内括号与重复标识符。
pub const RUST_SAMPLE: &str = r#"// IDEA 风格编辑器演示：试着把光标放在括号或重复词（如 item / prefix）上
#[derive(Debug, Clone)]
pub enum Priority {
    Normal,
    Urgent,
}

#[derive(Debug, Clone)]
pub struct TaskItem {
    pub id: usize,
    pub title: String,
    pub tags: Vec<String>,
    pub priority: Priority,
}

impl TaskItem {
    /// 格式化单条任务标题（注意字符串里的 "(demo)" 与 "[tag]" 不参与代码括号匹配）
    pub fn formatted_title(&self, prefix: &str) -> String {
        let clean_title = self.title.trim();
        format!("[{}] {} ({} tags)", prefix, clean_title, self.tags.len())
    }
}

pub trait SummaryRenderer {
    fn render_all(&self, items: &[TaskItem]) -> Vec<String>;
}

pub struct TaskFormatter {
    prefix: String,
}

impl TaskFormatter {
    pub fn new(prefix: &str) -> Self {
        Self {
            prefix: prefix.to_string(),
        }
    }
}

impl SummaryRenderer for TaskFormatter {
    fn render_all(&self, items: &[TaskItem]) -> Vec<String> {
        items
            .iter()
            .filter(|item| !item.title.is_empty() && !item.tags.is_empty())
            .map(|item| item.formatted_title(&self.prefix))
            .collect()
    }
}

fn main() {
    let sample_items = vec![
        TaskItem { id: 1, title: "实现 AST 扩大选区".into(), tags: vec!["tree-sitter".into(), "ast".into()], priority: Priority::Urgent },
        TaskItem { id: 2, title: "支持 IDEA 可逆多光标".into(), tags: vec!["cursor".into(), "keymap".into()], priority: Priority::Normal },
        TaskItem { id: 3, title: "高亮全部匹配标识符".into(), tags: vec!["highlight".into(), "search".into()], priority: Priority::Normal },
    ];

    let formatter = TaskFormatter::new("IDEA");
    for line in formatter.render_all(&sample_items) {
        println!("{line}");
    }
}
"#;

/// TypeScript / TSX 默认示例。
const TS_SAMPLE: &str = r#"// 示例：包含 (注释里的假括号) 与嵌套结构，用于测试 AST、大纲与括号跳转
export interface TaskItem {
  id: number
  title: string
  tags: string[]
}

export class TaskFormatter {
  private readonly prefix: string

  constructor(prefix: string) {
    this.prefix = prefix
  }

  formatItem(item: TaskItem): string {
    const cleanTitle = item.title.trim()
    // 字符串中的 "[测试]" 不应干扰外层括号匹配
    return `[${this.prefix}] ${cleanTitle} (${item.tags.length})`
  }

  renderAll(items: TaskItem[]): string[] {
    const activeItems = items.filter((item) => {
      return item.title.length > 0 && item.tags.length > 0
    })

    return activeItems.map((item) => this.formatItem(item))
  }
}

const sampleItems: TaskItem[] = [
  { id: 1, title: "实现 AST 扩大选区", tags: ["ast", "select"] },
  { id: 2, title: "支持 IDEA 可逆多光标", tags: ["cursor", "keymap"] },
  { id: 3, title: "高亮全部匹配标识符", tags: ["highlight", "search"] },
]

const formatter = new TaskFormatter("IDEA")
for (const line of formatter.renderAll(sampleItems)) {
  console.log(line)
}
"#;

/// JavaScript 默认示例。
const JS_SAMPLE: &str = r#"// IDEA 风格编辑器演示（JavaScript）：注释与字符串中的 "(括号)" 会自动跳过
class TaskFormatter {
    constructor(prefix) {
        this.prefix = prefix;
    }

    formatItem(item) {
        const cleanTitle = item.title.trim();
        return `[${this.prefix}] ${cleanTitle} (${item.tags.length} tags)`;
    }

    renderAll(items) {
        return items
            .filter((item) => item.title.length > 0 && item.tags.length > 0)
            .map((item) => this.formatItem(item));
    }
}

const sampleItems = [
    { id: 1, title: "实现 AST 扩大选区", tags: ["tree-sitter", "ast"] },
    { id: 2, title: "支持 IDEA 可逆多光标", tags: ["cursor", "keymap"] },
    { id: 3, title: "高亮全部匹配标识符", tags: ["highlight", "search"] },
];

const formatter = new TaskFormatter("IDEA");
for (const line of formatter.renderAll(sampleItems)) {
    console.log(line);
}
"#;

/// Python 默认示例。
const PYTHON_SAMPLE: &str = r#"# 示例：包含 (注释里的假括号) 与缩进块，演示 Python 大纲与编辑操作
from dataclasses import dataclass


@dataclass
class TaskItem:
    id: int
    title: str
    tags: list[str]


class TaskFormatter:
    prefix: str

    def __init__(self, prefix: str) -> None:
        self.prefix = prefix

    def format_item(self, item: TaskItem) -> str:
        clean_title = item.title.strip()
        # 字符串中的 "[测试]" 不应干扰括号匹配
        return f"[{self.prefix}] {clean_title} ({len(item.tags)})"

    def render_all(self, items: list[TaskItem]) -> list[str]:
        active = [item for item in items if item.title and item.tags]
        return [self.format_item(item) for item in active]


sample_items = [
    TaskItem(1, "实现 Python 语法高亮", ["python", "outline"]),
    TaskItem(2, "支持 IDEA 可逆多光标", ["cursor", "keymap"]),
    TaskItem(3, "演示字段上下快速跳转", ["ctrl-up", "ctrl-down"]),
]

formatter = TaskFormatter("IDEA")
for text in formatter.render_all(sample_items):
    print(text)
"#;

/// Go 默认示例。
const GO_SAMPLE: &str = r#"// 示例：包含 (注释里的假括号) 与结构体，演示 Go 大纲与字段跳转
package main

import (
	"fmt"
	"strings"
)

type TaskItem struct {
	ID    int
	Title string
	Tags  []string
}

type TaskFormatter struct {
	prefix string
}

func (f *TaskFormatter) FormatItem(item TaskItem) string {
	cleanTitle := strings.TrimSpace(item.Title)
	// 字符串中的 "[测试]" 不应干扰括号匹配
	return fmt.Sprintf("[%s] %s (%d)", f.prefix, cleanTitle, len(item.Tags))
}

func (f *TaskFormatter) RenderAll(items []TaskItem) []string {
	result := make([]string, 0, len(items))
	for _, item := range items {
		if item.Title != "" && len(item.Tags) > 0 {
			result = append(result, f.FormatItem(item))
		}
	}
	return result
}

var sampleItems = []TaskItem{
	{ID: 1, Title: "实现 Go 结构体大纲", Tags: []string{"go", "struct"}},
	{ID: 2, Title: "支持 Ctrl+上下跳字段", Tags: []string{"outline", "jump"}},
}

func main() {
	formatter := &TaskFormatter{prefix: "IDEA"}
	for _, line := range formatter.RenderAll(sampleItems) {
		fmt.Println(line)
	}
}
"#;

/// Markdown 示例：涵盖各级标题、列表、任务清单、引用、围栏代码块与表格。
const MARKDOWN_SAMPLE: &str = r#"# IDEA 风格编辑器 Markdown 语法全览

这份文档全面展示常见 **Markdown** 与 **GFM（GitHub Flavored Markdown）** 语法结构，
同时可直接体验 `⌘F12` 大纲层级、`⌃↑/⌃↓` 标题跳转与 `⌘E` 章节级扩选。

## 1. 行内文本样式与链接

- **加粗重点**、*斜体强调*、***粗斜体组合*** 与 ~~已废弃写法~~
- 行内代码片段：`normalizeSelections(selections, text.length)`
- 普通链接：[Freewind Demos](https://github.com/freewind-demos) 与自动网址 https://example.com/docs

## 2. 列表、缩进与任务清单

1. 光标导航与选区扩展
   1. 按 `⌘←` 在缩进处触发 Smart Home
   2. 按 `⌘[` / `⌘]` 在 `[链接文本](地址)` 与代码块括号间跳转
2. 当前迭代任务清单
   - [x] 支持 `Rust` / `TypeScript` / `Python` / `Go` 多语言大纲
   - [x] 支持 `⌘G` 跳转到指定行与大纲弹窗过滤
   - [ ] 持续补充实用交互与快捷键体验

## 3. 引用块与围栏代码块

> IDEA 风格的列光标扩展会记录锚点行、头行与目标列，
> 按反方向键时先收回多出的列光标，再向反方向展开。

```ts
// 代码块内部包含 # 号不应被误识别成 Markdown 大纲标题
interface MarkdownPreviewConfig {
  showLineNumbers: boolean
  tabSize: number
}

const config: MarkdownPreviewConfig = { showLineNumbers: true, tabSize: 2 }
```

```bash
# 启动本地构建与测试
cargo test && cargo run --release
```

## 4. GFM 对比表格

| 模式 | 大纲提取来源 | 行注释前缀 | AST 扩选最高层 |
| :--- | :---: | :---: | ---: |
| TypeScript | 接口 / 类 / 字段 / 方法 | `//` | 函数与类作用域 |
| Markdown | `#` 多级章节标题 | `//` | 所属章节全文段 |
| 纯文本 | 无程序符号（空大纲） | 无 | 自然段落与全文 |

### 5. 脚注与快捷键提示

把光标停在本段任意位置连按 `⌘E`，会依次选中「单词 → 行 → 段落 → 所属章节 → 全文」[^1]。

[^1]: 章节边界按同级或更高级别 `#` 标题自动划分。
"#;

/// 纯文本示例：无语法树，用于演示能力裁剪与词/行/段扩选。
const PLAIN_TEXT_SAMPLE: &str = r#"今天下午和产品、客户端同学一起过了一遍编辑器需求（记录时间：2026-12-07）。
先说结论：普通文本场景下虽然没有编程语言的语法树，但行操作、多光标和括号配对依然很好用。

先试一下第一类操作：Smart Home 与选区跳转。
    这一行前面刻意留了四个空格缩进，按 Cmd+Left 会先停在“这一行”的“这”字前，再按一次才回到第 0 列。
    在句子中间按 Opt+Left 或 Opt+Right 可以按中英文词边界跳转，按住 Shift 就会同步拉出选区。

再试一下第二类操作：多光标批量改写与复制删行。
待办事项一：整理快捷键默认键位（保证多光标与选区栈顺手）
待办事项二：补充大纲弹窗显示与 Ctrl+Up / Ctrl+Down 字段跳转
待办事项三：核对纯文本模式下的能力裁剪（自动隐藏注释/大纲/格式化）

你可以选中上面某个“待办事项”，然后连按“选中下一个匹配”或“选中全部匹配”，
也可以把光标放到“待办事项”前面，按列扩出三行光标同时修改前缀，按错多加一行时随时用向上键收回。

最后还有两组经常顺手用到的普通文本操作（已确认可直接体验）：
1. 把光标停在任意单词里连续按 Cmd+E，会按「词 -> 整行 -> 整段 -> 全文」逐层扩大选区。
2. 按 Cmd+D 复制当前行、Cmd+Y 删除当前行、Opt+Up/Down 上下移动一整行，或者用 Cmd+G 跳转到任意行。
"#;
