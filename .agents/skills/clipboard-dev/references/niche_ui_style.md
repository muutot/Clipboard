# 小众 UI 样式待审清单

> 本文件只记录当前源码中局部、低频、尚未形成共识的 UI 样式与遗漏。它不是项目通用规范，也不是复制模板。除非任务明确要求审阅或修复这里的条目，否则先保持现状。

## 使用规则

- 新开发不得因为本文件记录了某种写法，就在别处复用它。
- 只有经过人工审阅并确认可推广的内容，才迁移到 `css-theming.md` 或 `settings-panels.md`。
- 修复时一次只处理一个可验证的小范围样式问题，避免顺手重构主界面。
- 条目状态统一为：`待审`、`接受为局部例外`、`计划统一`、`已处理`。
- 更新条目时以当前源码和实际渲染为证据，不以 TODO 的完成标记代替检查。

## 当前待审项

| 状态   | 范围                 | 当前证据                                                                                                                                                                                                                                                                                                                                                               | 后续审阅问题                                                                                                                                         |
| ------ | -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| 已处理 | 代码与 Markdown 预览 | `CodeEditor.svelte`、`CodePreview.svelte` 表面/文字/边框/行号已接入 `--code-*` 主题变量；语法 token 由 highlight.js 类名映射到 `app.css` 的 `[data-code-theme]` 变量域（`vs-dark`/`one-dark`/`github-light`/`solarized-light`），`--code-fg` fallback 引用 `--text-primary`（`app.css` 代码高亮段即证据）                                                              | 已裁定：代码表面随代码高亮主题（设置 `theme.codeTheme`，"auto" 由 bootstrap 按应用配色解析）；token 色相属于内容渲染，固定在各主题域内，不再作为待办 |
| 待审   | 独立图片查看器       | `routes/viewer/+page.svelte` 的控制按钮、提示和遮罩使用固定 `#`/`rgba` 颜色                                                                                                                                                                                                                                                                                            | 媒体查看器是否被定义为固定深色沉浸层；若是，应明确例外边界                                                                                           |
| 待审   | 详情图片全屏         | `DetailPanel.svelte` 的图片遮罩和全屏控件仍有固定黑白透明色                                                                                                                                                                                                                                                                                                            | 是否与独立 viewer 共用一套“媒体层 token”，还是保持局部固定色                                                                                         |
| 已处理 | 主界面分类色         | `services/clipboard/mapping.ts::SOURCE_TONE_COLORS` 的 red/blue/violet 为固定色（`neutral` 已用 `var(--text-muted)`）；`ClipboardCard.svelte` 的 `source-dot` 由此取值                                                                                                                                                                                                 | 判定为**内容语义色**（应用类别编码），保持固定：随主题变色会让"红色应用"在明暗主题下含义不同；已在代码注释写明边界，不再视为待办                     |
| 已处理 | Select 箭头          | 原记录不成立：`.settings-select` 的内嵌 `#999` data-URI 箭头实为 `#777` 且是**死代码**——触发器是 `CustomSelect.svelte` 里的 `<button>`，永远被 `.custom-select .settings-select` 覆盖，箭头本体是 `AppIcon` + `var(--text-faint)`；全仓无原生 `<select>`                                                                                                               | 已删除永不生效的 `appearance` 重置与 data-URI 箭头；若日后引入原生 `<select>`，平台原生箭头反而更合适                                                |
| 待审   | 主界面阴影           | 搜索建议、下拉框、卡片对话框、快捷键帽等使用固定黑色透明阴影                                                                                                                                                                                                                                                                                                           | 是否需要通用 shadow token；当前不要为了消除字面量而机械替换                                                                                          |
| 已处理 | 忽略应用面板         | `IgnoredAppsSettingsPanel.svelte` 已复用共享 header、scroll、feedback、auto-save、toggle 基础规则，隐私设置改用标准 `setting-card` 结构，仅保留传输面板布局和必要 modifier                                                                                                                                                                                             | 新增共享基础样式时继续放入 `settings-shared.css`，不要在此面板重新复制                                                                               |
| 已处理 | 设置父容器           | `StorageSettingsDialog.svelte` 已复用共享 heading、scroll、slider、feedback、auto-save 等基础规则，仅保留内置模块的密度和输入 reset modifier                                                                                                                                                                                                                           | 内置模块的新特例必须是 modifier，不得复制整套共享 primitive                                                                                          |
| 已处理 | 未定义变量           | 仓库不再引用未定义变量：次要按钮 hover 改用 `--hover-bg`（原 `--row-hover`），更新对话框改用 `--selection-color`（原 `--info-color`），忽略应用面板不再使用 `--text-inverse`                                                                                                                                                                                           | 保持语义变量唯一拼写；新增颜色一律走 ThemeColors 契约                                                                                                |
| 待审   | 非主题 fallback      | 侧栏用量条使用 `var(--accent-color, #746dff)`，仓库未定义 `--accent-color`                                                                                                                                                                                                                                                                                             | 是否应统一到 `--accent` 或 `--selection-color`                                                                                                       |
| 已处理 | 排序拖拽态           | `GeneralSettingsPanel.svelte` 的 `.sort-drag-over` 轮廓与背景均已改用 `--selection-color`（背景经 `color-mix` 15%）                                                                                                                                                                                                                                                    | 已统一到选中态语义色；如需独立“拖拽目标”语义再议                                                                                                     |
| 待审   | 局部字号/圆角        | Keyboard、Theme、统计等低频控件仍有 9/10/11/12/14/16/17px 或 4/7px 等固定值（图标缓存面板已 token 化）                                                                                                                                                                                                                                                                 | 哪些属于真正的几何特例，哪些应映射到 `--settings-*`                                                                                                  |
| 已处理 | 内联布局             | Keyboard 配置卡的内联样式已改为命名 class（`.config-bar-actions`、`.config-bar-btn`，现位于 `KeyboardSettingsPanel.svelte`）                                                                                                                                                                                                                                           | 新布局样式一律使用命名 class 并放入正确设置层级                                                                                                      |
| 已处理 | Keyboard 层级        | Keyboard 配置卡已从 shell（breadcrumb 行与二级导航之间）移入 `KeyboardSettingsPanel.svelte`，作为“全局”分类的首张卡片；键盘分组页签顺序为 全局/条目操作/快速复制/切换                                                                                                                                                                                                  | 已遵守统一 shell 顺序；配置卡归面板内容区                                                                                                            |
| 已处理 | 设置页硬编码文案     | 设置搜索条目（Keyboard/OCR/统计/数据库维护等）的标题与描述已全部接入 i18n（`settings-search.ts` 引用 `keyboard.*`/`storage.*`/`statistics.*`/`settingsSearch.*` 键），`locales.test.ts` 全量扫描源码点分键防止回归                                                                                                                                                     | 仅搜索别名关键词（中英混合搜索词）按设计保留字面量；新增条目一律走 i18n 键                                                                           |
| 待审   | 精简模式作用域       | `TODO.md` 于 2026-11-08 重建，已不再记录“精简模式滑块同时影响设置窗口布局”                                                                                                                                                                                                                                                                                             | 需要真实运行设置窗口确认传播链路，再决定拆分主界面与设置界面变量                                                                                     |
| 待审   | 主题完成声明         | 旧 TODO 曾声称“组件硬编码颜色已全部替换”，当前 TODO 不再记录该声明，源码扫描仍能看到上述局部固定色                                                                                                                                                                                                                                                                     | 审阅时区分主题 UI、内容渲染、媒体遮罩和无障碍强制色，重新界定验收口径                                                                                |
| 待审   | AppIcon/组件计数文档 | 旧 reference 曾记录固定 icon/组件/服务数量，容易迅速失效                                                                                                                                                                                                                                                                                                               | 继续只记录职责与 source symbol，不再维护脆弱数量                                                                                                     |
| 待审   | 彩色图标模式         | `types/clipboard.ts::DEFAULT_ICON_COLORS` 为每个图标绑定默认十六进制色，`general.iconColors` 支持逐图标覆盖，仅在 `general.colorIcons` 开启时生效；琥珀/收藏族（`star`/`filter`/`edit`/`pause`）已由 `defaultIconColor` + `LIGHT_ICON_COLOR_OVERRIDES` 按亮/暗解析（亮色 `#9a6b00`，暗色 `#e2c05d`，`scripts/theme-contrast.test.mjs` 锁定），其余色族仍为固定十六进制 | 剩余色族（蓝/青/紫/橙/红/绿/粉/中性）是否也提供亮色变体，还是保持为可选品牌风格色板                                                                  |
| 已处理 | 实心按钮文字色       | `--selection-color` / `--danger-color` 实心背景改用 `--selection-solid` / `--danger-solid`（暗色按 80%/82% 压暗）配白色文字，悬停用 `-hover` 加深（`IconCacheSettingsPanel.svelte`、`UpdateDialog.svelte`、`ConfirmDialog.svelte`、`OnboardingOverlay.svelte` 等）                                                                                                     | 已裁定：白字保留，暗色压暗填充即可保持 4.5:1；`--on-*` 语义或运行时亮度推导暂不引入                                                                  |

## 暂时接受但不可推广的局部写法

以下写法可能有合理原因，未审阅前不要直接归类为缺陷：

- `app.css` 在 `forced-colors` 和 `prefers-contrast` 媒体查询中使用系统色或固定高对比色。
- 图片/视频类遮罩使用黑色透明层，以确保任意媒体内容上的控制可见。
- 代码语法 token 使用各 `[data-code-theme]` 域内的固定配色（内容渲染例外），不与 `--text-primary` 混合派生。
- 圆形旋钮、胶囊 badge、全屏遮罩等使用 `50%`/`999px`，这类几何值不一定适合设置圆角 token。
- 主题色预览 swatch 通过内联 `background-color` 展示用户选择的实际颜色。
- slider 的 `--slider-pct`、磁盘用量的动态 width 等数据驱动内联 style。

## 后续人工审阅建议

每次只选择一个表格条目，并按以下顺序审阅：

1. 在默认暗色、亮色、自定义主题中截图或运行对比。
2. 确认它属于通用 UI、设置 UI、媒体/内容渲染，还是无障碍例外。
3. 若可推广，先定义语义与所有使用者，再更新通用 reference。
4. 若只接受为局部例外，在表格中写明理由和边界。
5. 若计划统一，拆成独立最小提交，补静态检查和视觉验证。
6. 完成后将状态改为 `已处理`，附上新的 source symbol 或测试/截图证据；不要只写“看起来已统一”。

## 新发现的记录模板

```markdown
| 待审 | <页面/组件> | <直接源码或运行证据> | <需要人工决定的问题> |
```

不要把临时设计想法、一次性任务说明或未经验证的猜测写进本文件。
