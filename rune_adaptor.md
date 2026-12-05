# Rune 迁移总纲（rune_adaptor）

- 分支：`rune`（自 `v1.8.6` 切出）
- 基线版本：1.8.6
- 文档状态：草案 v0.4 —— 范围、发布与版本决策已全部收敛到第 18 章（ADR-01…ADR-15）
- 上游：`anomalyco/rune`，实测 rev `10feeb1f400a778e59e28cee93051bdd126b814b`，许可证 **MIT**（与项目 AGPL-3.0-only 兼容）
- 依据：本文件收敛了「能否用 Rune 替代 Svelte/Tauri 前端」的实测评测，所有数字均为同机实测，方法见第 10 章

> 阅读方式：第 1–3 章决定「做不做」，第 4–10 章决定「怎么做」，第 11–16 章决定「怎么排期与验证」，第 17–18 章是停止条件与决策记录。

---

## 1. 决策摘要

### 1.1 一句话结论

可以替代，但**不是「替换前端框架」，而是「换掉应用外壳并用 Rust 重写全部 UI」**：Rune 没有 DOM/CSS，也没有在 Tauri WebView 内嵌 Rune 的路径（`LayerHost` 仅支持 Apple `CAMetalLayer`），因此只能在两条路里二选一。

### 1.2 关键收益（实测，同机同口径）

- 内存：当前 8 进程合计 **415–536 MiB** 工作集 → Rune 单进程 **90–120 MiB**，**省 300–420 MiB（约 −75%）**
- 进程数：8 → 1（去掉 Rust host + 6 个 WebView2 子进程的结构）
- 常驻稳定性：Rune 窗口隐藏 15s 前后内存不变（38.3 → 38.3 MiB 私有工作集）；当前实现隐藏后仍维持 423 MiB
- 附带收益：137 个 IPC 命令变成直接函数调用，去掉大对象 JSON 序列化与重复副本

### 1.3 关键代价

- 前端 86 个 Svelte（23,217 行）+ 191 个 TS（32,637 行，其中测试 16,653 行）全部用 Rust 重写，测试同时重写
- **自定义 CSS 降级为 token 覆盖**（无 CSS 引擎，ADR-01），用户不能再写任意选择器
- 无内置打包 / 签名链路，需自建；更新检查逻辑可复用（ADR-03）
- Rune 为 pre-release，只能 pin git rev，且需在 workspace 根维护整套 `[patch.crates-io]`
- 三平台一等公民（ADR-02），Windows 尤其需要自证成熟度

### 1.4 是否值得做的判据

- 目标是**内存 / 常驻成本 / 单进程** → 值得，量级是 300 MiB，不是数量级
- 目标是**UI 迭代速度** → 不值得，Rust 手写布局比改 CSS 慢 3–5 倍
- 结论：**先做 2–3 周 spike 验证三个硬约束，再决定是否进入 M0**

---

## 2. 现状基线（迁移输入）

### 2.1 运行时与技术栈

| 项         | 值                                                                                                  |
| ---------- | --------------------------------------------------------------------------------------------------- |
| 桌面外壳   | Tauri 2.12.1（features：`protocol-asset`、`tray-icon`、`devtools`）                                 |
| 前端       | SvelteKit（`adapter-static`，SPA）+ Svelte 5 + Vite                                                 |
| 前端依赖   | `@tauri-apps/api`、`@tauri-apps/plugin-dialog`、`highlight.js`                                      |
| Rust       | edition 2024，本地 dev/release 均为 opt-level 0（极速构建档）                                       |
| 插件       | `tauri-plugin-dialog`、`tauri-plugin-autostart`                                                     |
| 平台范围   | Windows / macOS / Linux 三平台（ADR-02）；51 个文件含 macOS `cfg`、73 个含 Linux `cfg`              |
| 更新检查   | 纯 Rust：`reqwest` 直连 GitHub/GitCode release API + `semver` 比较，无 Tauri updater（ADR-03）      |
| 主窗口     | `main` 730×700（min 730×500），`decorations:false`、`transparent:true`、`visible:false`，运行时创建 |
| 其它窗口   | `settings`、`float` 由运行时 `WebviewWindowBuilder` 创建                                            |
| CSP        | 允许 `style-src 'unsafe-inline'`；`assetProtocol` 已启用（空 scope）                                |
| 已知不一致 | `tauri.conf.json` 的 `version` 仍写 `1.8.5`，分支为 `v1.8.6`，M0 时需确认                           |

### 2.2 代码规模盘点

| 层          | 规模                                                                                  |
| ----------- | ------------------------------------------------------------------------------------- |
| Svelte 组件 | 86 文件 / 23,217 行                                                                   |
| TypeScript  | 191 文件 / 32,637 行（生产 85 / 15,984；测试 106 / 16,653）                           |
| CSS         | 2 文件 / 1,386 行（`src/lib/styles/settings-shared.css` 等）                          |
| i18n        | 5 文件 / 169,787 B（`en.ts` 64,456、`zh-CN.ts` 62,417）                               |
| Rust        | 264 文件 / 82,504 行                                                                  |
| Tauri 命令  | **137**                                                                               |
| 页面路由    | `+layout.svelte`、`+page.svelte`（主）、`settings/+page.svelte`、`float/+page.svelte` |

### 2.3 组件目录分布

| 目录          | 文件 | 行数   | 内容                                  |
| ------------- | ---- | ------ | ------------------------------------- |
| `card/`       | 8    | 2,368  | 列表卡片、内容预览、来源/标签         |
| `common/`     | 11   | 1,799  | 通用控件、上下文菜单、可编辑菜单      |
| `detail/`     | 14   | 3,837  | 详情、编辑器、Markdown、图片/文件预览 |
| `layout/`     | 7    | 1,238  | 窗口布局、头部、侧栏                  |
| `onboarding/` | 1    | 300    | 首次引导                              |
| `settings/`   | 38   | 10,223 | 28 个设置面板 + 3 个对话框/条目组件   |

### 2.4 前端服务与控制器

- `src/lib/controllers/`：`history.svelte.ts`、`search.svelte.ts`、`bulk.svelte.ts`、`window-lifecycle.ts`（主窗口状态机）
- `src/lib/services/`：`clipboard.ts`（33 KB，最大）、`settings.ts`、`storage.ts`、`source-mapping.svelte.ts`、`background-operations.svelte.ts`、`update.ts`、`toast.ts` 等
- `src/lib/utils/`：`content/`(15)、`keyboard/`(8)、`layout/`(9)、`search/`(14)、`settings/`(10)、`store/`(14)

### 2.5 后端模块（**可复用主体**）

| 模块                                                                         | 文件 | 行数   | 迁移处理                                             |
| ---------------------------------------------------------------------------- | ---- | ------ | ---------------------------------------------------- |
| `platform/`                                                                  | 72   | 15,443 | 保留，剥离 `tauri` 类型（托盘/快捷键/窗口/DPI/拖拽） |
| `storage/`                                                                   | 58   | 17,137 | 原样保留（SQLite、迁移、WAL）                        |
| `commands/`                                                                  | 47   | 18,555 | **拆解**为 core API，去掉 `#[tauri::command]` 包装   |
| `sync/`                                                                      | 13   | 7,246  | 保留                                                 |
| `export/`                                                                    | 8    | 4,034  | 保留                                                 |
| `content/`                                                                   | 9    | 2,807  | 保留（内容解析/归一化）                              |
| `config/`                                                                    | 4    | 2,686  | 保留（serde 结构可直接复用）                         |
| `cli/`                                                                       | 6    | 2,572  | 保留（已有独立入口）                                 |
| `search/`                                                                    | 8    | 2,257  | 保留（Tantivy）                                      |
| `ocr/`                                                                       | 7    | 2,158  | 保留（oar-ocr）                                      |
| `keyboard/`                                                                  | 6    | 1,520  | 保留（快捷键模型），窗口层替换                       |
| `memory/`                                                                    | 7    | 935    | 保留（内存统计，见第 10 章门禁）                     |
| `performance/`                                                               | 5    | 466    | 保留                                                 |
| `domain/`、`tags/`、`privacy/`                                               | 5    | 459    | 保留                                                 |
| 根 `lib.rs` / `item_operations.rs` / `state.rs` / `background_operations.rs` | —    | 2,373  | 需重写（`tauri::State`/`AppHandle` 耦合最重）        |

### 2.6 前后端契约

- **命令**：137 个，分布为 `capture` 7、`clipboard` 34、`config` 45、`files` 8、`sync` 6、`ocr` 6、`system` 9、`export` 9、`api` 4、`float` 2、`background_operations` 2、`cleanup` 2、`update` 2
- **事件**：Rust 侧 `emit` 驱动前端刷新（剪贴板新增、设置变更、后台任务进度、更新状态）
- **资源协议**：`asset://` 用于图标与图片；迁移后改为内存/文件直读
- **单实例**：自定义实现（项目目录锁文件 + 通知已有实例），非 Tauri 插件，可原样保留
- **CLI**：已在 `main.rs` 中先于 GUI 解析，独立于前端

### 2.7 内存与进程基线（实测）

| 场景                                     | 进程 | 私有工作集 | 工作集        | 私有提交   |
| ---------------------------------------- | ---- | ---------- | ------------- | ---------- |
| debug + 真实数据库，托盘驻留 6h          | 8    | 53.0 MiB   | **423 MiB**   | 1459 MiB ⚠ |
| debug + 隔离配置（Vite 未就绪）          | 7    | 109.8 MiB  | 415 MiB       | 176 MiB    |
| `docs/PERFORMANCE_V1_8.md`（可见主窗口） | —    | 205.2 MiB  | **536.1 MiB** | 288.4 MiB  |

> ⚠ 长跑实例的提交值疑似 debug 分配器碎片，不作为基线；WebView2 子进程的「私有/共享」拆分在不同计数口径下差异较大，**统一以工作集（任务管理器口径）为主指标**，私有工作集为辅。

---

## 3. 为什么不能「只换前端框架」

### 3.1 三条可行路径

| 方案                    | 做法                                                         | 可行性                                          | 结论                   |
| ----------------------- | ------------------------------------------------------------ | ----------------------------------------------- | ---------------------- |
| A. 在 WebView 内嵌 Rune | 用 `LayerHost` 把 Rune 画面贴进 WebView                      | Windows 不支持（`LayerHost` 仅 `CAMetalLayer`） | ✗                      |
| B. 换壳重写             | 去掉 Tauri/WebView，Rune 直接做窗口与全部 UI，复用 Rust core | 技术可行                                        | ✓ 唯一路径             |
| C. 保持现状             | 继续 Svelte + WebView                                        | 可行                                            | 内存维持在 400–500 MiB |

### 3.2 为什么混合方案不成立

- Rune 是**应用级**框架（`App`/`AppSpec`/事件循环/GPU 表面），不是可挂载的组件库
- 窗口所有权冲突：Tauri 与 Rune 都想做 `winit` 事件循环宿主，同一进程不能有两个
- 因此「局部替换某个 Svelte 组件」不存在；替换粒度最小是「一个窗口」

### 3.3 保持不变的部分（迁移不应触碰）

- 数据库 schema、迁移、WAL、回收站、收藏、标签语义
- 搜索索引（Tantivy）、分词、分页与缓存策略
- OCR 管线与模型加载
- 同步/备份/加密/导出格式
- 隐私与默认值策略（`docs/DEFAULTS_AND_PRIVACY.md`）
- CLI 行为与退出码
- 自触发抑制、敏感内容、忽略应用等业务规则

---

## 4. 目标架构

### 4.1 分层

```
rune-app/            (bin)  窗口、事件循环、托盘、快捷键、路由
  └─ ui/                    页面与组件（纯函数 view(state) -> El）
  └─ view-model/            把 core 数据整理成 UI 直接可渲染的结构
      └─ core-*             与 UI 无关的 Rust crate（storage/search/ocr/sync/export/config）
```

### 4.2 crate 划分

- `clipboard-core`：domain 类型、错误、路径、配置 serde（**零 UI 依赖**）
- `clipboard-storage`：SQLite、迁移、仓储层
- `clipboard-search`：Tantivy、查询解析、分页
- `clipboard-ocr`：OCR 抽象与实现
- `clipboard-sync`：同步/备份/加密/outbox
- `clipboard-platform-win` / `clipboard-platform-mac` / `clipboard-platform-linux`：托盘、全局快捷键、剪贴板监听、窗口特效（按 `#[cfg]` 分平台，共享 trait 放在 `clipboard-platform`）
- `clipboard-ui`：组件与主题（依赖 `rune`、`rune-kit`）
- `clipboard-app`：`main.rs` + `AppSpec` + 路由 + 生命周期

### 4.3 线程与事件模型

- **UI 线程**：唯一持有 `App` 与 UI 状态，所有布局/绘制在此
- **后台 worker**：存储写入、Tantivy 提交、OCR、同步、缩略图解码；通过 `Tx` 把结果投回 UI 循环
- **剪贴板监听**：平台线程（`WM_CLIPBOARDUPDATE`）→ 去抖 → 入库 → `Tx` 通知 UI
- **托盘/快捷键**：平台消息循环回调 → `Tx`
- **禁止**：UI 线程里做 IO、解码、索引查询（当前 `invoke` 异步语义要显式保留）

### 4.4 状态模型

- Rune 是「状态结构 + `view(&State) -> El`」+ 显式事件回调（`on_click(|s| …)`），**没有 `$state/$derived/$effect`**
- 拆分原则：`AppState { window: WindowState, list: ListState, detail: DetailState, settings: SettingsState, toast: … }`，每块独立更新，避免整树重算
- 派生值用普通函数/缓存结构，不要模拟响应式图
- 变更通知：`Tx::wake` 类机制触发重绘，而不是逐字段信号

### 4.5 生命周期

- 托盘常驻：关闭主窗口 = 隐藏，不退出（延续现有 `hide_main_window`）
- 单实例：保留现有锁文件协议，新实例把启动参数转交已有实例并唤醒窗口
- 真实退出：托盘菜单「退出」→ 统一 shutdown（停监听、join worker、flush DB、提交索引）
- 开机自启：沿用 `tauri-plugin-autostart` 的注册表实现或改 `rune::login_item`

### 4.6 目录布局（建议）

```
src-tauri/            保留，逐步抽 crate（与分支并存，降低风险）
rune/
  Cargo.toml          workspace：clipboard-app / clipboard-ui / core crates
  crates/…
  assets/             图标、字体
```

> 先在 `src-tauri/` 内抽 crate，`rune/` 只放新壳，避免一次性搬 3.2 MB 后端。

### 4.7 错误与可观测性

- 统一 `thiserror` 错误层；UI 只处理「可展示错误」与「日志」
- 保留 `logging.rs` 的文件日志与轮转
- panic 边界：worker 崩溃不得拖垮 UI；UI panic 需落盘
- 迁移期保留 `--trace`/性能计数器埋点

---

## 5. 框架概念映射（Svelte 5 → Rune）

| Svelte / Web            | Rune                                     | 备注                      |
| ----------------------- | ---------------------------------------- | ------------------------- |
| `$state`                | 普通结构体字段                           | 显式 `&mut State`         |
| `$derived`              | 纯函数 / 预计算字段                      | 不要建依赖图              |
| `$effect`               | 事件回调内显式更新                       | 副作用集中在 handler      |
| 组件 + `props`          | `fn view(s: &State) -> El` + 参数        | 组件即函数                |
| `{#if}` / `{#each}`     | `el` 的条件/`virtual_rows`/`items`       | 大列表必须 `virtual_rows` |
| `{#key}`                | `key()`                                  | 复用/重建语义需逐处对照   |
| `on:click`              | `on_click(                               | s                         | …)` | 事件冒泡模型不同 |
| `bind:value`            | `TextEdit` 状态 + `on_input`             | 输入法组合期要单独处理    |
| `onMount` / `onDestroy` | 初始化函数 / `Drop`                      | 生命周期显式化            |
| store / context         | 共享 `State` 字段或 `Arc`                | 跨窗口广播需自建          |
| CSS transition          | `transition(Transition)`（`el::motion`） | 弹簧/缓动参数重调         |
| `tabindex` / focus      | `el::focus` / 焦点作用域                 | 键盘导航需重测            |
| `aria-*`                | AccessKit 节点                           | 语义需逐控件标注          |
| DOM 测量                | 布局读回（`layout`/`layout_watch`）      | 虚拟列表高度缓存          |
| `{@html}`               | **无对应能力**                           | 见 8.2/8.3/8.4            |

**反模式（禁止照搬）**：用全局可变单例模拟 store、在 `view` 里做 IO、每次事件重建整棵树、用字符串拼接当样式系统。

---

## 6. 样式系统迁移

### 6.1 现状

- 2 个 CSS 文件 1,386 行 + 组件内 `<style>`（分散在 86 个 `.svelte` 中，未计入）
- 主题变量（`--accent`、`--selection-color` 等）由设置面板写入行内样式
- 深浅色 + 自定义主题 + 自定义 CSS 三层叠加

### 6.2 目标

- `Theme` 结构体：颜色 token、间距刻度、圆角、字号、阴影、动效曲线
- 语义 token 命名与现有 CSS 变量一一对应（迁移可核对，共 41 个已存在的 `--*` 变量，见 6.8）
- 主题切换 = 换 `Theme` 实例 + 重绘，无 CSSOM
- 用户可覆盖的子集由 ADR-01 定义；内部 token 不暴露

### 6.3 布局映射

- flex → `el::row/column/pills`（gap/justify/align）
- grid → `el::grid`（若能力不足，用嵌套 flex 退化）
- absolute/overlay → `el::stack`/`overlay`/`isolates`
- sticky 头部 → `el::sticky`
- 滚动 → `el::scroll(ScrollSpec)`
- 裁剪/圆角 → `clip` + 圆角半径（注意子元素裁剪）

### 6.4 尺寸与响应式

- 断点：现有 `520/760/1000px` 三类宽度分支（见 `docs/CUSTOM_CSS.md` 的验证矩阵）
- 最小窗口 730×500 是硬约束，所有面板必须在此尺寸可用
- DPI：100%/125%/150%/200% 逐个验证像素对齐（`pixel_snap`）

### 6.5 字体与文本

- 中文优先字体栈需显式配置（Rune 用 parley/fontique，系统回退行为不同）
- 等宽字体用于代码预览与编辑器
- 行高/字距/换行策略（CJK 断行、`word-break`）需逐项对照

### 6.6 图标与图片

- SVG 图标 → `rune-image`/`resvg` 或预栅格化
- 应用图标缓存沿用现有 `IconCache` 目录
- 高 DPI 下按 scale 选择位图尺寸

### 6.7 视觉细节清单

阴影、边框、渐变、透明度、模糊（backdrop）、圆角、选中态、hover 态、禁用态、焦点环、滚动条外观。

### 6.8 自定义 CSS → token 覆盖（**已决策：方案 B**）

现状（`docs/CUSTOM_CSS.md`）：用户可写选择器/嵌套/`@media`/动画，普通声明自动提升 `!important`，上限 65,536 UTF-16。

**ADR-01：改为 token 覆盖，不实现 CSS 引擎。**（用户已确认；ADR-08 接受主题包 JSON）

- 用户改的是**枚举过的 token 集合**，不是选择器；保存后立即作用于全部窗口
- token 名与现有 CSS 变量 **1:1 对齐**，迁移与回归可逐项核对：
  - 颜色：`--accent`、`--bg-app`、`--bg-settings`、`--surface-bg`、`--card-bg`、`--input-bg`、`--statusbar-bg`、`--hover-bg`、`--selection-color`、`--border-color`、`--border-subtle`、`--text-primary` / `--text-secondary` / `--text-muted` / `--text-faint`、`--placeholder-color`、`--danger-color` / `--success-color` / `--warning-color`、`--favorite-color`、`--scrollbar-color`、`--modal-scrim`、`--shadow-float`
  - 字号：`--font-size-base`、`--font-size-cardTitle`、`--font-size-cardPreview`、`--font-size-secondary`、`--font-size-small`、`--font-size-tiny`
  - 代码配色：`--code-bg`、`--code-fg`、`--code-gutter-bg`、`--code-comment`、`--code-keyword`、`--code-string`、`--code-number`、`--code-function`、`--code-type`、`--code-variable`、`--code-attr`、`--code-tag`、`--code-heading`、`--code-meta`、`--code-line-number`
- 新增非颜色 token（原 CSS 无对应）：`radius-card`、`radius-panel`、`radius-control`、`density`（行高/间距倍率）、`animation-scale`
- 编辑体验：颜色选择器 + 数值输入 + 实时预览；**不提供**任意 CSS 文本输入
- 持久化：`general.themeOverrides`（JSON）+ `general.themePack`；校验失败保留旧值
- 兼容：旧 `general.customCss` 不清空、不再应用；首次进入给出一次性提示
- 明确不做：`@import`、任意选择器、动画关键帧、字体面
- 主题包（ADR-08/09）：token 预设的导入/导出 JSON，可整体切换；设置面板提供导入/导出入口与内置预设

### 6.9 迁移校验

- 每个页面在 6 种组合下截图对比（深/浅 × 520/760/1000 宽，见现有验证矩阵）
- 允许的差异：字体渲染亚像素、1px 圆角，其余需逐项说明

---

## 7. 功能模块迁移矩阵

### 7.1 主窗口

- **头部/搜索**：搜索框（中文 IME）、过滤芯片、排序、快捷键聚焦
- **列表**：虚拟滚动（`virtual_rows`）、分组/时间分隔、多选与 Shift 区间、拖拽排序、右键菜单、空态
- **卡片**：文本摘要、图片缩略图、文件图标、来源应用、标签色、收藏星标、时间、选中/悬停
- **详情**：文本（等宽/换行/查找高亮）、图片（缩放/平移）、文件列表、富文本、Markdown、代码高亮
- **编辑器**：行内编辑、撤销/重做、自动保存/手动保存、焦点与 Esc 语义
- **浮动窗**：`float` 路由的点击穿透/置顶/尺寸记忆
- **窗口控制**：无边框拖拽、最小化/隐藏、置顶、全屏、多显示器位置恢复
- **键盘**：方向键导航、Enter 复制、Delete 删除、Esc 清空搜索、Tab 焦点链

### 7.2 设置（28 面板）

| 分组   | 面板                                                                                           | 迁移要点                                  |
| ------ | ---------------------------------------------------------------------------------------------- | ----------------------------------------- |
| 通用   | `GeneralGeneral`、`GeneralItems`、`GeneralSearch`、`GeneralWindow`                             | 字段最多，与 `config` 命令 45 个强耦合    |
| 外观   | `Theme`、`Layout`、`FontSize`、`IconColors`、`IconCache`、`CustomCss`                          | 主题 token 化；CustomCss 见 6.8           |
| 存储   | `StoragePaths`、`StorageLimits`、`StorageTools`、`StorageSettingsDialog`、`Backup`、`Transfer` | 路径选择需 Rune 文件对话框；迁移/备份保留 |
| 内容   | `IgnoredApps`、`SensitiveContent`、`TagManagement`、`TagRules`、`SourceMapping`                | 列表编辑、颜色选择器需自建                |
| 能力   | `Ocr`、`Sync`、`Keyboard`、`FloatPanelClick`                                                   | OCR/同步保留后端，前端重画                |
| 信息   | `Statistics`、`About`、`UpdateDialog`                                                          | 图表需自绘（无 canvas 库）                |
| 通用件 | `SettingEntry`                                                                                 | 行/分组/开关/滑块/下拉的基元              |

### 7.3 引导

- `onboarding/`（1 组件 300 行）：首启权限说明、托盘提示、快捷键教学
- 迁移后需保持「只出现一次」的持久化标记语义

### 7.4 托盘与菜单

- 托盘图标 + 菜单（显示/隐藏、暂停监听、设置、退出）
- 菜单项动态状态（暂停勾选）
- **ADR-04：优先用 Rune 内置 `tray`**，统一菜单模型与事件循环；`tray-icon` 仅作回退
- 保留现有 `SystemTray` 行为语义（含「关闭=隐藏」）

### 7.5 快捷键

- 全局快捷键（呼出/粘贴上一条等）注册与冲突处理
- 窗口内快捷键表（`src/lib/utils/keyboard/` + 后端 `keyboard/`）
- 用户自定义键位持久化与展示
- **ADR-04：优先用 Rune 内置 `hot`**；现有 `global-hotkey` 0.10 依赖仅作回退
- 回退条件：任一平台缺冲突检测、按下/抬起语义不一致，或多键组合不可用

### 7.6 多窗口

- `main` / `settings` / `float` 三个窗口
- 跨窗口设置广播（当前靠事件）→ Rune 需自建 `Arc<Mutex>` 共享 + 主动刷新
- 窗口位置/尺寸/置顶记忆

### 7.7 拖拽

- 从资源管理器拖入文件 → 入库
- 从列表拖出 → 文件/文本
- 拖拽预览、光标反馈、跨 DPI

### 7.8 反馈层

- Toast、确认对话框、输入对话框、进度（后台操作）
- 统一到 `rune::message_dialog` + 自建 toast 队列

### 7.9 更新（**ADR-10：2.0 纳入自动安装**）

- 现状（已核实）：`commands/update.rs` 用 `reqwest` 直连 GitHub / GitCode 的 release API，`semver` 比较版本，返回 `UpdateInfo`；目前**只有检查**，UI 打开 release 页面
- **ADR-03：复用现有 Rust 检查逻辑**，只去掉 `#[tauri::command]` 包装；不引入 Tauri updater
- **ADR-10：2.0 做应用内下载与安装**，流程：
  1. 检查：沿用现有 API，用户在设置里选 GitHub / GitCode 源
  2. 下载：流式写入临时目录，按 manifest 校验 **SHA-256**（现有 release 已按平台发布 `checksums-*.txt`）
  3. 安装：Windows 静默执行 NSIS（`/S`）；macOS 挂载 dmg → 替换 `.app` → 重启；Linux 替换 AppImage 或调用 deb/rpm 包管理器
  4. 重启：安装完成后拉起新版本；失败保留旧版本并提示
- 安全：仅接受 https、校验和匹配、版本严格递增；拒绝降级与跨源混用
- 需新增：`latest.json` 或等价 manifest（版本、平台、URL、SHA-256、发布说明）
- **ADR-13：manifest 与产物三处同发**——GitHub release 资产、GitCode 镜像（现有 `sync-gitcode.yml`）、独立 CDN；三处内容必须完全一致
- 已知限制：macOS 按现有策略不公证（ADR-11），首次启动可能被 Gatekeeper 拦截，处理方式见 ADR-14

### 7.10 CLI / HTTP API

- 已有独立解析入口，迁移后直接调用 core crate
- 输出格式、退出码、`--help` 文本保持一致
- 新增「复制数据」命令（ADR-12），供预览构建与测试使用
- HTTP API 的端口、鉴权、CSRF/来源校验保持现状

### 7.11 同步 / 备份 / 导出

- 后端逻辑保留，只重画 UI（进度、冲突、加密口令）
- 保持 outbox 与重试语义

### 7.12 OCR

- 触发入口（详情页/批量）、进度、结果展示
- 模型加载与内存占用需单测（当前 2,158 行）

### 7.13 隐私与内容策略

- 敏感内容遮罩、忽略应用、剪贴板自触发抑制
- 迁移不得改变判定顺序与默认值

---

## 8. 关键功能深水区（逐项给方案）

### 8.1 自定义 CSS

已决：token 覆盖（ADR-01），白名单与命名见 6.8。

- 额外设计：token 校验（颜色格式/数值范围）、跨窗口广播、旧 `customCss` 迁移提示
- 校验用例：非法颜色回退、超范围字号钳制、导入主题包缺字段、旧配置存在但未启用

### 8.2 Markdown 渲染

- 现状：`parseMarkdown()` + `{@html}` + CSS 排版
- 目标：`rune-kit` Markdown（流式渲染、代码块、表格）
- 差异点：链接点击、图片加载策略（远程图被屏蔽的提示）、自定义样式钩子
- 验收：同一份样例文档在两种实现下结构一致（标题层级、列表、表格、代码块）

### 8.3 代码高亮编辑器

- 现状：透明 `textarea` 叠在 `{@html}` 高亮层上（`CodeEditor.svelte` 440 行附近）
- 目标：`rune-edit` + `rune-highlights`（80 语言）
- 难点：光标/选区与高亮帧同步、长行横向滚动、Tab/撤销
- 备选：只保留只读高亮预览，编辑能力降级

### 8.4 富文本 / HTML 内容

- 剪贴板里的 `text/html` 不能直接渲染
- 方案：白名单解析为结构化片段（标题/段落/列表/链接/粗斜体）→ Rune 元素
- 明确不支持：任意 CSS、内联样式、脚本、iframe

### 8.5 中文 IME

- Rune 有 Win32 IMM32 bridge，但需自测：候选窗定位、组合期文本、光标跟随、快速切换
- 重点场景：搜索框、编辑器、重命名对话框
- 验收：微软拼音 + 搜狗输入法各一轮

### 8.6 图片与缩略图

- 解码线程池 + 尺寸分级缓存
- 图像图集上限默认 64 MiB，可调；需与列表一次性加载大量缩略图的场景对齐
- 大图详情页：按视口分辨率解码，避免全尺寸常驻

### 8.7 虚拟滚动

- `virtual_rows` 支持可变高度与 overscan
- 需实现：选中锚点保持、滚动到项、分组头吸顶、拖动自动滚动
- 性能门槛：10,000 条列表 60fps 滚动

### 8.8 托盘与常驻

- 隐藏窗口后不占 GPU 提交，内存稳定（已实测）
- 剪贴板监听在窗口隐藏时仍工作（后台线程，与 UI 解耦）

### 8.9 透明窗口与系统材质

- `WindowOptions{ transparent: true }` + `window_backdrop`（Win11 Mica/Acrylic）
- 现有「背景图/透明度」设置需验证与材质叠加效果
- 已知坑：透明窗口 + 自定义背景会互相抵消（现有 `lib.rs` 有相关注释）

### 8.10 无障碍

- Rune 用 AccessKit 暴露节点；需逐控件补 label/role
- 验证工具：Windows Narrator / Accessibility Insights
- 门槛：主路径（列表、详情、设置）可仅用键盘完成

---

## 9. 契约与数据层改造

### 9.1 137 命令 → core API

- 按域重组：`capture`(7)、`clipboard`(34)、`config`(45)、`files`(8)、`sync`(6)、`ocr`(6)、`system`(9)、`export`(9)、`api`(4)、`float`(2)、`background_operations`(2)、`cleanup`(2)、`update`(2)
- 原则：命令体只做参数解析与错误映射，业务逻辑下沉到 core crate
- 迁移时保留旧签名（参数名/字段名）以便对照测试

### 9.2 事件 → 订阅

- Rust `emit` → UI 侧显式订阅表（`EventBus` + `Tx` 唤醒）
- 需保留的语义：设置变更广播、剪贴板新增、后台任务进度、窗口状态

### 9.3 序列化

- 去掉 JSON 往返：命令参数/返回值直接是 Rust 类型
- 保留 serde 仅用于：数据库行、配置文件、CLI JSON 输出、同步协议

### 9.4 大对象传输

- 文本/图片/文件列表避免多次复制；优先 `Arc<str>`/`Arc<[u8]>`
- 图片走解码缓存句柄，不经过 base64

### 9.5 asset 协议与 CSP

- `asset://` 不再需要 → 删除 `protocol-asset`、CSP 相关配置
- 安全边界改为：文件路径白名单在 core 层校验

### 9.6 数据兼容

- 数据库/配置路径不变（`%APPDATA%/com.clipboard.desktop`）
- schema 版本不变；迁移期允许两个前端读同一份数据（只读验证）
- 回退保证：旧版本必须能打开新版本写过的数据（不加新字段的不兼容变更）

### 9.7 配置与环境

- 单实例锁、日志目录、便携模式、自定义资源根
- 环境变量与 CLI 参数解析保持一致

---

## 10. 性能与内存预算

### 10.1 目标值

| 场景                       | 目标（工作集） | 上限    |
| -------------------------- | -------------- | ------- |
| 托盘隐藏驻留               | 50–70 MiB      | 90 MiB  |
| 主窗口可见（空/小数据）    | 90–110 MiB     | 140 MiB |
| 主窗口 + 1,000 条 + 缩略图 | 110–150 MiB    | 200 MiB |
| 大图详情                   | +按视口解码    | 250 MiB |
| 设置窗口                   | +15–25 MiB     | +40 MiB |

### 10.2 测量方法（可复现）

- 进程树遍历（`Win32_Process` 父子链）
- 指标：`WorkingSet`（主）、`WorkingSetPrivate`（辅）、`PrivateMemorySize`（提交）、`GPUProcessMemory.SharedUsage`
- 采样点：启动 6s / 18s / 隐藏 15s / 重显 10s
- 固定夹具：同一数据库副本、同一窗口尺寸、同一主题

### 10.3 对比口径

- 现状基线取 423 MiB（真实数据库、托盘驻留）
- 对比时注明构建档（debug vs release）与是否含 devtools

### 10.4 回归门禁

- CI 或本地脚本：`--until-idle` 后采样，超阈值失败
- 每次合并到 `rune` 分支记录一次数值到 `docs/PERFORMANCE_RUNE.md`

### 10.5 启动预算

- 冷启动到首帧 ≤ 400ms（目标），≤ 700ms（上限）
- 首次运行（建库/建索引）单独计时

### 10.6 输入与帧率

- 键盘导航与滚动 60fps；搜索输入到结果 ≤ 100ms（沿用现有 `main-search-latency` 测试口径）

---

## 11. 里程碑计划

> 估时为**单人、熟悉 Rust、但不熟悉 Rune**的粗估，含自测不含返工缓冲；总缓冲 +30%。

### M0 骨架与构建（3–5 人日）

- 建立 `rune/` workspace、pin rev、复制 `[patch.crates-io]`
- 空窗口 + 透明/无边框 + 托盘 + 单实例
- 接入现有 `logging`、路径、配置读取（只读）
- **验收**：双击启动，托盘可退出，内存 ≤ 60 MiB
- **产出**：`docs/PERFORMANCE_RUNE.md` 首个基线

### M1 主路径只读（10–15 人日）

- 历史列表虚拟滚动 + 搜索（读现有 DB/Tantivy）
- 详情文本展示 + 复制
- 键盘导航 + Esc/Enter
- **验收**：73 条真实数据可浏览；10,000 条假数据 60fps；内存 ≤ 140 MiB
- **闸门**：中文 IME 在搜索框可用，否则暂停评估

### M2 写入路径（10–15 人日）

- 新增捕获（监听线程）→ 列表实时刷新
- 删除/收藏/标签/回收站
- 编辑与保存
- **验收**：与现有版本行为逐条对照（含自触发抑制、去重、顺序）

### M3 设置全量（20–30 人日）

- 28 面板分 3 批：通用/外观 → 存储/内容 → 能力/信息
- 主题 token 系统 + 深浅色 + 字号/密度
- 跨窗口设置广播
- **闸门**：CustomCss 决策已落地

### M4 系统集成（8–12 人日）

- 托盘菜单、全局快捷键、多窗口、浮动窗、开机自启、窗口位置恢复
- **验收**：三窗口并存；快捷键冲突提示正确

### M5 富内容（15–25 人日）

- 图片/文件预览、富文本、Markdown、代码高亮、OCR 入口
- **验收**：10 类内容类型逐项对照（文本/链接/HTML/RTF/图片/多文件/文件夹/颜色/代码/Markdown）

### M6 打包与自动更新（17–32 人日）

- 三平台打包沿用现有矩阵（ADR-11）：Windows NSIS、macOS arm64 dmg、Linux deb/rpm/AppImage
- 签名策略沿用现状：Windows 走 SignPath（token 存在时生效），macOS 不公证
- 复用现有更新检查；新增 manifest + 下载 + SHA-256 校验 + 静默安装 + 重启（ADR-10）
- manifest 与产物三处同发：GitHub / GitCode / CDN（ADR-13）
- CI：三平台矩阵构建 + 产物 + checksums 上传
- **验收**：三平台各自「旧版 → 检查 → 下载 → 安装 → 重启到新版」全链路

### M7 平台与候选发布（25–40 人日）

- Windows / macOS / Linux 三平台适配（ADR-02）：托盘、快捷键、剪贴板监听、窗口特效、文件对话框
- 无障碍、DPI、多显示器、Wayland/X11、长时稳定性（24h）
- **验收**：发布候选清单全绿

### 汇总

- 合计 **约 110–178 人日**，加 30% 缓冲 ≈ **143–232 人日**（6.5–10.5 个月单人）

---

## 12. 验收标准（DoD）

### 12.1 功能等价

- 逐条勾选 `README.md` 功能表 + `docs/USER_GUIDE.md` 主流程
- 任何降级必须在本文「差异登记」中记录并经确认

### 12.2 视觉

- 主窗口/设置/浮动窗在 6 种主题×尺寸组合下截图对比
- 差异仅允许字体亚像素与 1px 圆角

### 12.3 性能

- 见 10.1 表格；超出上限即不通过

### 12.4 平台

- Windows 10/11、macOS（Apple Silicon）、Linux（X11 + Wayland）均为一等公民（ADR-02）
- Intel macOS 不在矩阵内（`ort-sys` 无预编译 ONNX Runtime），与现有 release 一致（ADR-11）
- 每个平台的托盘/快捷键/剪贴板/窗口特效必须在该平台 CI 或真机上验收，编译通过不算完成

### 12.5 数据安全

- 升级/回退双向可打开
- 断电/崩溃后 DB 可恢复（WAL）
- 备份/导出产物与旧版一致

---

## 13. 测试与验证策略

### 13.1 单元

- core crate 全部可测，不依赖窗口
- 迁移后的业务规则必须与现有 Rust 测试一一对应（现有 156 个文件含测试）

### 13.2 组件快照

- `rune --snap` 输出渲染树/图片，纳入 golden 对比
- `--tree` 用于结构断言（等价于 DOM 断言）

### 13.3 集成

- 真实 SQLite 夹具（脱敏数据）跑仓储/搜索/同步
- 保持现有 `test:rust` 语义

### 13.4 端到端

- `--until-idle` + 脚本事件：启动→搜索→复制→删除→退出
- 覆盖：IME、拖拽、托盘、多窗口

### 13.5 视觉回归

- CI 生成 PNG，像素差异阈值 + 人工复核

### 13.6 平台 CI

- Windows 为主；`#[cfg]` 分支必须有对应 job，否则视为未完成

### 13.7 手工清单

- 微软拼音/搜狗、125%/150% DPI、双屏、HDR、休眠唤醒、长时运行

---

## 14. 风险登记册

| ID  | 风险                                        | 概率 | 影响 | 缓解                               | 触发条件                    |
| --- | ------------------------------------------- | ---- | ---- | ---------------------------------- | --------------------------- |
| R01 | Rune pre-release 频繁破坏性变更             | 高   | 高   | pin rev + 季度升级窗口 + 隔离 fork | 一个月内 3 次无法构建       |
| R02 | Rune 在 Windows 成熟度不足（IME/托盘/材质） | 中   | 高   | M1/M4 前置闸门                     | M1 闸门失败                 |
| R03 | token 覆盖无法满足 CSS 用户                 | 中   | 中   | 主题包 + 迁移提示（ADR-01/08）     | 用户强烈要求选择器能力      |
| R04 | 三平台打包/签名 + 自动安装链路              | 确定 | 高   | 沿用现有矩阵（ADR-11）；逐平台验证 | Gatekeeper/杀软拦截安装     |
| R05 | `[patch.crates-io]` 维护成本                | 高   | 中   | 记录 vendor 脚本与升级步骤         | 每次上游 bump 需改 5+ crate |
| R06 | 中文 IME 边缘场景                           | 中   | 高   | M1 专项验收                        | 候选窗错位/组合期丢字       |
| R07 | 无障碍退化                                  | 中   | 中   | AccessKit + Narrator 测试          | 主路径不可键盘完成          |
| R08 | 迁移期双前端维护                            | 高   | 中   | 限时分支 + 冻结新功能              | 分支超过 3 个月             |
| R09 | 数据兼容破坏                                | 低   | 高   | 只加字段不改语义 + 回退测试        | schema 变更未兼容           |
| R10 | 团队不熟悉 Rune，迭代变慢                   | 高   | 中   | 先 spike + 组件库化                | M3 超期 50%                 |
| R11 | 构建时间/CI 成本上升                        | 中   | 低   | sccache + 精简 workspace           | 单次构建 > 10min            |
| R12 | 三平台维护成本（矩阵翻三倍）                | 高   | 中   | 平台 crate 隔离 + CI 矩阵          | 单平台回归频繁              |

---

## 15. 分支与仓库策略

### 15.1 分支定位

- `rune`：实验分支。**ADR-05：先按限时 spike 执行，M2 结束时评估**是否长期并存
- 不合并回 `v1.8.x`，除非 M7 通过
- **ADR-06：预览构建独立**——独立 identifier `com.clipboard.desktop.rune`、独立数据目录、独立单实例锁，可与正式版同时运行
- 期间 `v1.8.x` 继续修复 bug；`rune` 定期 rebase 或 cherry-pick 关键修复

### 15.2 目录策略

- 第一阶段：只新增 `rune/` 与 crate 抽取，不改 `src/`（保证可随时放弃）
- 第二阶段（M2 后）：删除 `src/`、`src-tauri` 中的 Tauri 耦合

### 15.3 同步策略

- 优先 cherry-pick 数据层/安全修复到 `rune`
- UI 相关修复不回溯（两边实现不同）

### 15.4 提交规范

- 沿用 gitmoji + 英文 message + 单单元提交
- 迁移类提交 scope 建议：`[rune]`、`[core]`、`[ui]`

### 15.5 文档

- 本文为唯一的迁移总纲；细节进 `docs/RUNE_*.md`
- 每次里程碑更新本文状态与实测数字

### 15.6 发布路径

- 若成功：`rune` → `core`（或新主分支）→ **`2.0.0`**（ADR-15）
- 预览构建版本号：`2.0.0-rune.N`（预发布）
- 若失败：分支归档，保留 crate 抽取成果

---

## 16. 工作量与编排

### 16.1 模块估算

| 模块                | 人日  |
| ------------------- | ----- |
| 壳/窗口/托盘/快捷键 | 12–18 |
| 列表 + 搜索 + 详情  | 20–30 |
| 设置 28 面板        | 20–30 |
| 编辑器 + 富内容     | 15–25 |
| 打包/更新/CI        | 19–36 |
| 平台/无障碍/打磨    | 25–40 |

### 16.2 并行边界

- 按 crate 划分所有权，避免多人改同一 `AppState`
- `clipboard-ui` 内按目录划分（list/detail/settings/common）
- 共享文件（`AppState`、主题 token、路由）由主代理独占

### 16.3 节奏建议

- 单人：按 M0→M7 串行，每 2 周一个可运行版本
- 双人：一人 core/平台，一人 UI，M1 后并行

---

## 17. 放弃条件（Kill Criteria）

满足任一即停止投入并归档分支：

1. M1 闸门失败：中文 IME 在搜索框不可用，或主窗口工作集 > 200 MiB
2. token 覆盖 + 主题包（ADR-01/08）被判定无法满足用户核心诉求
3. Rune 连续两个月无法在任一目标平台稳定构建/运行
4. 累计投入超过 40 人日仍未通过 M2 行为对照
5. 三平台维护成本导致里程碑连续两个阶段超期 50% 以上
6. 上游停止维护或改为不兼容许可

---

## 18. 决策记录（ADR）与遗留问题

### 18.1 已决事项

| ID     | 议题            | 结论                                                  | 依据                                                              |
| ------ | --------------- | ----------------------------------------------------- | ----------------------------------------------------------------- |
| ADR-01 | 自定义 CSS      | **token 覆盖（方案 B）**，不做 CSS 引擎               | 无 CSS 引擎；按 6.8 的白名单保留可调性                            |
| ADR-02 | 平台范围        | **Windows / macOS / Linux 三平台一等公民**            | 现有 51 个文件含 macOS `cfg`、73 个含 Linux `cfg`，不宜收缩       |
| ADR-03 | 更新机制        | **复用现有 Rust 检查逻辑**，不引入 Tauri updater      | `commands/update.rs` 已用 `reqwest` + `semver` 直连 release API   |
| ADR-04 | 托盘/全局快捷键 | **优先 Rune 内置 `tray`/`hot`**，外部 crate 仅回退    | 单一事件循环、统一菜单模型；`global-hotkey` 0.10 已在依赖中作后备 |
| ADR-05 | 分支生命周期    | **先按限时 spike 执行，M2 结束时评估**                | 投入与风险尚未量化                                                |
| ADR-06 | 预览构建        | **本分支独立构建**，独立 identifier/数据目录/单实例锁 | 避免两个前端同写 SQLite/WAL                                       |
| ADR-07 | UI 只读查询接口 | **不新增**，UI 直接调用现有仓储层                     | 少一层维护；Q7 已确认                                             |
| ADR-08 | 主题包          | **接受 JSON 主题包**（token 预设导入/导出）           | 与 ADR-01 同一机制                                                |
| ADR-09 | 主题包 UI       | **做导入/导出界面** + 内置预设                        | Q9 已确认                                                         |
| ADR-10 | 应用内自动安装  | **纳入 2.0**：下载 + 校验 + 静默安装 + 重启           | Q10 已确认；release 已按平台发布 `checksums-*.txt`                |
| ADR-11 | 发布矩阵/签名   | **沿用现有方案**                                      | Win NSIS+SignPath；mac arm64 不公证；Linux deb/rpm/AppImage       |
| ADR-12 | 预览数据 CLI    | **提供**独立「复制数据」命令                          | Q12 已确认；供测试与用户迁移                                      |
| ADR-13 | 发布通道        | **manifest 与产物三处同发**：GitHub / GitCode / CDN   | Q13 已确认；`sync-gitcode.yml` 已存在                             |
| ADR-14 | macOS 首启引导  | **一次性引导页 + 手动兜底**，不自动去隔离             | Q14 交由本方案；不绕过系统安全机制                                |
| ADR-15 | 首个正式版本号  | **`2.0.0`**                                           | Q15 已确认                                                        |

### 18.2 决策细节与回退条件

**ADR-03 更新机制**

- 现状已核实：`check_for_update` / `get_release` 用 `reqwest` 请求 GitHub / GitCode release API，`semver` 比较版本，返回 `UpdateInfo`；**没有下载/静默安装**，UI 只是打开 release 页面
- 迁移动作：删除 `#[tauri::command]` 包装，逻辑整体保留
- 自动安装按 ADR-10 在 2.0 实现，检查逻辑仍是同一份代码

**ADR-10 自动安装（三平台）**

- **manifest**：发布时生成 `latest.json`（或按平台分文件），字段含版本、平台、下载 URL、SHA-256、大小、发布说明；由 release 工作流在草稿转正前写入
- **校验**：下载完成后比对 SHA-256（现有 `checksums-<platform>.txt` 是同一来源），不匹配则删除临时文件并报错
- **Windows**：`*-setup.exe /S` 静默安装，安装器负责关闭并重启应用；失败回滚不适用，保留旧安装包供手动重试
- **macOS**：挂载 dmg → 校验 `.app` 签名/结构 → 替换 `/Applications` 内副本 → `open -n` 重启；未公证时首次启动会被 Gatekeeper 拦截，需引导页
- **Linux**：AppImage 直接替换自身文件后 `exec` 重启；deb/rpm 交由系统包管理器（需要提权，默认不做，只提示）
- **回退**：任何一步失败都保持旧版本可运行；不删除旧版本备份直到新版首次成功启动
- 工作量：+5–10 人日（已计入 M6 17–32）

**ADR-11 发布矩阵与签名**

- Windows x64：NSIS，SignPath Authenticode（`SIGNPATH_API_TOKEN` 存在时生效，否则保持未签名且流程为绿）
- macOS arm64：dmg，**不签名、不公证**（与现状一致）
- Linux x64：deb/rpm/AppImage（`targets: "all"`）
- **Intel macOS 排除**：`ort-sys` 无预编译 ONNX Runtime，OCR 依赖无法构建
- Rune 版沿用同一矩阵，不新增签名要求；迁移期间 release 工作流只改构建命令与产物路径

**ADR-12 预览构建的数据复制**

- 新增 CLI 子命令（建议 `clipboard-desktop --copy-data-from <dir>` 或独立 `rune-copy-data`），只读源目录、目标为预览数据目录
- 供 Q12 的自动化测试与用户首次迁移使用
- 复制前检查源库是否被占用；复制后校验 schema 版本

**ADR-04 托盘与快捷键**

- Rune 的 `tray`/`hot` 与自身事件循环、菜单模型一体，能直接反映 UI 状态
- 外部 `tray-icon` + `global-hotkey` 需与 Rune 消息泵共存，多一套生命周期与 DPI 处理
- 回退触发：M4 时任一平台缺动态菜单、图标模板态、快捷键冲突检测或多键组合

**ADR-05 / ADR-06 分支与预览构建**

- 预览版 identifier：`com.clipboard.desktop.rune`
- 数据目录独立；首次启动提供「从现有安装复制数据」入口（只读源库，复制后源库关闭）
- 独立单实例锁，允许与正式版同时运行
- 预览版数据可丢弃，不承诺与正式版双向同步

**ADR-13 发布通道（"全放"）**

- 三个位置同发同一份 `latest.json` 与同一组产物：
  1. GitHub Release 资产（主发布点）
  2. GitCode 镜像（现有 `sync-gitcode.yml` 手动触发；需扩展为同时同步 manifest 与 checksums）
  3. 独立 CDN（新建，托管对象存储 + 自定义域名）
- **一致性规则**：三处的 SHA-256 必须逐字节一致；发布流程在推送第三处之前做一次交叉校验
- **客户端行为**：用户在设置里选定一个源后固定使用该源；某源不可用时提示用户手动切换，不静默混用（与 ADR-10 的安全条款一致）
- 三处同步 ≠ 允许跨源拼接：manifest 与产物必须来自同一源
- 新增工作量：CDN 托管与同步脚本约 2–4 人日，计入 M6

**ADR-14 macOS 未公证的首启引导**

推荐做法（已采纳）：

- **安装前检测**：读取 `com.apple.quarantine` 扩展属性；存在时在安装器阶段就提示，而不是等用户看到"已损坏"错误
- **安装后一次性引导页**：说明未公证原因（开源项目未加入 Apple Developer Program）→ 给出「系统设置 → 隐私与安全性 → 仍要打开」分步图文 → 提供「打开下载页手动安装」兜底 → 可勾选"不再提示"
- **不自动去隔离**：不调用 `xattr -d com.apple.quarantine`，不绕过 Gatekeeper
- **不阻塞主流程**：引导页可跳过；应用本身照常启动
- 文案需要 i18n（`en` / `zh-CN`）

**ADR-15 版本号**

- Rune 重写后的第一个正式版为 **`2.0.0`**，不经过 `1.9.0`
- 预览构建使用 `2.0.0-rune.N` 预发布版本号（`prerelease: true`），与正式版共存
- 1.8.x 继续维护 bug 修复，直到 2.0.0 正式发布

### 18.3 遗留问题

- Q16 独立 CDN 的托管方与域名（自建对象存储 / Cloudflare R2 / 其他）？
- Q17 `2.0.0` 是否需要为 1.8.x 用户提供「设置迁移向导」，还是只保留一次性提示？
- Q18 预览构建的 `2.0.0-rune.N` 是否需要单独的更新检查端点？

---

## 19. 附录

### A. Rune 能力速查（当前 rev 已验证）

| 能力            | 位置                                                             | 迁移用途  |
| --------------- | ---------------------------------------------------------------- | --------- |
| 应用壳/事件循环 | `rune::App`、`AppSpec`                                           | 主入口    |
| 布局原语        | `rune::el`（row/column/grid/stack/pills/scroll/sticky/backdrop） | 全部 UI   |
| 虚拟列表        | `el::virtual_rows`、`virtual_list`                               | 历史列表  |
| 动效            | `el::motion` / `transition`                                      | 过渡动画  |
| 剪贴板          | `rune::clipboard`（text/html/rtf/image/files）                   | 核心业务  |
| 富文本编辑      | `rune-edit`                                                      | 编辑器    |
| 托盘            | `rune::tray`                                                     | 托盘      |
| 全局快捷键      | `rune` hot 模块                                                  | 呼出      |
| 文件对话框      | `rune::file_dialog`                                              | 存储路径  |
| 消息框          | `rune::message_dialog`                                           | 确认/提示 |
| 拖拽            | `rune::drag_out`、`app_drag`                                     | 拖入/拖出 |
| 登录项          | `rune::login_item`                                               | 开机自启  |
| 无障碍          | AccessKit 集成                                                   | a11y      |
| Markdown        | `rune-kit` markdown                                              | 详情      |
| 语法高亮        | `rune-highlights`（80 语言）                                     | 代码预览  |
| i18n            | `rune-i18n`                                                      | 多语言    |
| 图片/SVG        | `rune-image`、`resvg`                                            | 预览/图标 |
| 系统材质        | `window_backdrop`（Win11 Mica/Acrylic）                          | 透明窗口  |
| 无头工具        | `--snap` / `--tree` / `--trace`                                  | 测试      |

### B. 需要在 workspace 根 patch 的 crate

`winit`、`wgpu-hal`、`naga`、`accesskit` / `accesskit_windows`、`parley` / `parley_engine`、`tiny-skia-path`、`sctk-adwaita`、`naga-types` / `wgpu-naga-bridge`

- 上游提供 `scripts/vendor-*.sh` 重新生成；升级时逐个对照
- vendor 目录随仓库提交，体积与 review 成本需评估

### C. 137 命令分组

`capture`(7)、`clipboard`(34)、`config`(45)、`files`(8)、`sync`(6)、`ocr`(6)、`system`(9)、`export`(9)、`api`(4)、`float`(2)、`background_operations`(2)、`cleanup`(2)、`update`(2)

### D. 参考文件

- `docs/PERFORMANCE_V1_8.md`：现有内存实测
- `docs/PITFALLS.md`：多 WebView 内存/平台坑
- `docs/CUSTOM_CSS.md`：自定义 CSS 完整语义（迁移必读）
- `docs/DEFAULTS_AND_PRIVACY.md`：隐私默认值
- `docs/SEARCH.md`、`docs/OCR.md`、`docs/SYNC_V2.md`：子系统细节
- `docs/USER_GUIDE.md`：功能等价清单来源
- 上游 `C:\Users\admin\AppData\Local\Temp\opencode\rune-dev\`：`PLAN.md`、`ARCHITECTURE.md`、`crates/rune/README.md`、`examples/rich-clipboard`、`examples/settings`、`examples/kit-gallery`

### E. 术语

- **壳（shell）**：窗口 + 事件循环 + 系统集成，不含业务
- **core crate**：与 UI 无关的 Rust 业务库
- **spike**：限时可丢弃的可行性验证
- **闸门（gate）**：里程碑不可跳过的验收点
