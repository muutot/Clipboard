# Clipboard TODO

本清单于 2026-11-08 从零重建，仅依据本轮代码审计与竞品对照报告；不沿用旧 TODO 的条目、状态或结构。

依据：

- [代码审计报告](.agents/skills/code-auditor/result/v1.8.4-review/audit-report-Clipboard-2026-11-08.md)：7 项确认问题、2 项待实证风险，以及验证覆盖缺口。
- [竞品能力对照](.agents/skills/code-auditor/result/v1.8.4-review/competitor-review.md)：10 款竞品的官方证据、能力取舍和优先级。

报告及探针位于本地忽略目录，不随 Git 分发；下文保留问题、范围与验收条件，便于独立执行。报告结论对应历史快照，开始每个任务前必须核对当前源码与近期提交，避免重复修复。

## 执行与完成规则

- P0：优先处理隐私与现有核心操作可靠性；P1：后续可靠性和有价值的增强；P2：按证据及收益安排。
- Confirmed 表示报告已确认问题，不表示当前分支已修复；Suspected 必须先补证，不能直接当已确认缺陷实施。
- 所有复选框初始为未完成，不因报告完成、已有设置、测试 mock 或平台桩代码而勾选。
- 每个子项须有实现或调查结论、适当验证与证据记录；父项只有全部适用子项验收后才能完成。调查若排除问题，应记录原因并将条件性修复标为不适用。
- 每次提交一个最小、可独立验证的单元；修复阶段仅跑相关前后端测试，全部修复结束后运行一次最终集成检查。
- 保留批准的主页面风格；设置 UI/CSS 变更先执行 style gate，复用语义变量、共享组件及中英文文案。
- 使用隔离数据和合成敏感文本验证；清理、迁移及路径授权优先保护本地数据。

## P0：隐私保护

### F01 — 补齐默认敏感文本规则（Confirmed / High）

- [x] 修正默认敏感文本过滤遗漏，并证明正常内容未被过度拦截。
  - [x] 在当前源码复核并固化大写凭据、JSON 凭据、PKCS8 与加密私钥类型的遗漏用例，保留现有小写/RSA 对照。
  - [x] 扩展内置规则的大小写、JSON 键及标准私钥类型覆盖，保持用户自定义正则语义；空凭据值不作为敏感凭据。
  - [x] 验证旧配置如何获得修正后的默认规则；不得覆盖用户自定义模式。
  - [x] 核对自动采集与手动添加等入口的过滤策略，验证被拦截内容不进入数据库、搜索索引及同步队列。
  - [x] 增加普通代码、一般 JSON 与非敏感文本的误报对照，更新默认过滤的能力边界说明。

定位：`src-tauri/src/privacy/mod.rs`、`src-tauri/src/state.rs`。验收以真实规则与采集路径及明确的误报对照集为准，不能承诺识别所有秘密或零误报。

完成证据：`privacy::tests` 7 项、`structured_credentials` 4 项、`sensitive` 12 项相关 Rust 测试通过；真实配置加载/保存与 CLI/API 数据库、同步队列拒绝断言通过。自动采集在内容持久化前调用同一 `CapturePolicy`；搜索只消费持久化记录。

### F08 — 实证并处理原生保密/瞬态格式（已决策不做）

本项按 2026-11-17 用户决策整体移出实施范围，不再作为待办跟踪；排除理由与原始范围见「暂不纳入实施范围」。原文曾记录 Windows 私有非交互窗口站实验在写入剪贴板前被 `CreateWindowStationW` 拒绝（OS error 5），且无 macOS 环境——该实验不再继续。

## P0：核心功能与数据契约

### F03 — 导入 metadata 与资源清理一致性（Confirmed / Medium）

- [x] 修正异常 metadata 阻断全局资源清理及引用查询的问题。
  - [x] 用真实临时数据库复现 files 中的字符串项、非字符串路径、异常根结构及合法 metadata 对照。
  - [x] 在导入边界验证 metadata 对象、files 元素和路径字段类型，明确拒绝/修复及错误反馈策略。
  - [x] 加固 `list_storage_file_references`、`resource_reference_count` 的 JSON 类型处理（逐行 Rust 解析取代不安全的 SQL 提取），防止 malformed JSON 与字段类型错误。
  - [x] 为已有异常记录设计可恢复处理，覆盖活动记录、软删除记录及旧备份；不丢弃无法确认的资源引用后继续删除。
  - [x] 验证孤儿清理、重命名、共享资源计数和回收站场景；证明仍被引用的资源未被删除。
  - [x] 对齐导入、同步、仓储与清理的 metadata 契约，更新对应类型/维护说明。

定位：`export/import.rs`、`storage/repository/transactions.rs`、`storage/repository/impls.rs`、`commands/cleanup.rs`。验收必须包含真实 SQL 和文件保护断言。

完成证据：`metadata` 40 项、导入/备份 67 项、清理 11 项、同步 apply 8 项、资源引用相关 4 项测试通过；真实 SQLite 验证异常结构、软删除引用与事务回滚，真实临时文件验证孤儿删除且被引用文件保留。完全不可解析的 JSON 保持保守拒绝，并需显式修复记录。

### F02 — 批量粘贴目标生命周期（Confirmed / Medium）

- [x] 修正逐项消费一次性目标导致批量粘贴部分失败的问题。
  - [x] 将真实目标 take/重新武装语义纳入控制器与服务的跨层回归，覆盖至少三项；避免目标始终可用的 mock。
  - [x] 明确批次目标的所有权和失效边界，保持每次投递的窗口、PID、焦点及取消校验。
  - [x] 对齐前后端逐项投递结果、失败提示与选择集；成功项移除，失败/未投递项保留，避免重试重复投递。
  - [x] Windows 原生编辑器验证至少三项内容完整且顺序正确，检查剪贴板覆盖时机与目标读取时机。
  - [x] 原生验证用户切焦点、关闭目标窗口、取消、重复触发及部分失败；不得向错误窗口继续投递。
  - [x] 分平台记录真实支持与降级行为，更新批次目标契约和验证说明。

定位：`bulk.svelte.ts`、剪贴板服务、`commands/config/misc.rs`、Windows `paste_target.rs`。原生投递证据是父项完成条件。

实现/验证进度：已引入一次性目标的批次 UUID 租约、并发/焦点/超时/取消校验、失败停止与 finally 释放；86 项相关前端测试、1 项租约与 15 项热键测试通过，类型检查 0 错误。Windows 原生投递与租约契约已按下方记录验证；macOS/Linux 投递路径无真实环境，按分平台记录保持未验证（记录本身即交付物）。

分平台记录（2026-11-11）：批量投递的平台面为——Windows `hotkey/paste_target.rs` 前台跟踪 + Ctrl+V 合成（已原生验证，见下）；macOS `quick_paste.rs` NSWorkspace 激活 + CGEvent 合成（需辅助功能权限，缺失时显式报错）；Linux X11 xtest 合成并复验焦点/PID；Linux Wayland 仅 Sway/Hyprland + wtype，其余桌面显式 unsupported。macOS/Linux 真实 GUI 投递在本机无设备、CI runner 无 GUI 会话，保持未验证并记录为证据缺口而非缺陷；记录见 `docs/NATIVE_VERIFICATION.md` Item 5。

原生验证（2026-11-11，隔离 profile、生产 CSP 的嵌入式构建）：三项文本按列表顺序连续投递到记事本，UIA 读取内容与顺序完全一致，批次结束后剪贴板为最后一项、选择集清空；删掉外部引用文件后的三项批次只投递首项，第二项以 `resource-missing` 失败并停止，失败与未投递项保留在选择集。过程中发现并修复两个原生缺陷：隐藏窗口后 `navigator.clipboard.writeText` 返回 `NotAllowedError` 导致第二项无法写入（文本写入改走 `write_clipboard_text` 后端命令），以及隐藏窗口后无法再把前台交给目标（改为先移交焦点再隐藏，`misc.rs`/`paste_target.rs`）。租约契约用真实命令逐项验证：重复 `begin_paste_batch` 被拒（another paste batch is active）；成功后目标保持前台时 `validate_paste_batch` 通过，把主窗口切回前台（切焦点）或关闭记事本后同一租约返回 `target lost focus`，不会向错误窗口投递；`end_paste_batch` 后返回 `no longer active`。

### F04 — 特殊 ID 的键盘与滚动定位（Confirmed / Medium）

- [x] 修正导入 ID 拼接 CSS 选择器造成的异常。
  - [x] 统一使用安全转义或按 ID 维护的 DOM 引用，替换所有相关手写选择器。
  - [x] 验证引号、反斜线、方括号、Unicode 和普通 ID 的方向键选择、滚动定位及共享调用路径。
  - [x] 保持合法历史 ID 可用；长度边界与 CSS 转义分别处理。

定位：`src/routes/+page.svelte` 的 `moveSelection` 及其他 `[data-id]` 定位逻辑。

完成证据：安全属性比对覆盖引号、反斜线、方括号、Unicode 与普通 ID；真实主路由方向键焦点/滚动及共享键盘测试共 27 项通过。保留历史 ID，无新增存储限制。

### F05 — 完整 SemVer 更新比较（Confirmed / Medium）

- [x] 修正丢弃预发布优先级导致漏报更新的问题。
  - [x] 使用完整 SemVer 优先级，保留当前合法输入兼容，构建元数据不改变优先级。
  - [x] 回归 beta.1→beta.2、beta→同版本正式版、普通版本升级及构建元数据场景。
  - [x] 区分渠道选择与版本优先级，验证正式版不会意外降级到预发布版。
  - [x] 核对受支持预发布标签与更新源的实际返回格式，更新必要契约说明。

定位：`src-tauri/src/commands/update.rs`。此项不包含版本号升级或发布操作。

完成证据：更新模块 9 项 Rust 测试通过，覆盖数字预发布优先级、正式版升级、构建元数据、非法标签和既有短版本兼容。GitHub/GitCode 的 tag_name 保留完整后缀；latest 与按标签查询保持现有渠道行为，未新增预发布渠道。

### F06 — 外部引用文件的另存为（Confirmed / Medium）

- [ ] 统一外部文件引用的保存能力与 UI 入口。
  - [x] 复核大文件直通、拷贝失败回退及托管文件三种资源状态，固化当前 Save As 失败用例。
  - [x] 选择记录绑定的受约束保存方案，或在选择目的地前明确禁用并解释；保留托管路径授权边界。
  - [x] 对齐服务结果、UI 可用状态、错误提示及中英文文案，避免选完目的地才发现不支持。
  - [ ] 验证外部/托管/缺失源、符号链接、路径越界和目的地覆盖策略；不能开放任意 src 路径复制。
  - [x] 原生验证合法大文件保存或明确降级提示，更新资源来源与操作能力契约。

定位：`content/file_store.rs`、`commands/files/clipboard.rs`、主页面 `saveItem`。

实现/验证进度：新增记录 ID 绑定的 available/external/missing 能力预检，选择目的地前解释不支持或源缺失；实际保存仍重新授权。3 项真实主路由测试、36 项文件命令测试通过，类型检查 0 错误。真实 store_captured_file_references 回归覆盖低拷贝阈值直通、不可用目标目录的失败回退及托管成功，新增 1 项测试通过。原生提示与对话框、托管/外部/缺失源验证已于 2026-11-11 完成（见下方原生验证记录），其中 101 MB 外部引用记录的 Ctrl+S 只显示「外部引用暂不支持另存为」且不弹对话框，覆盖子项 5 的明确降级提示；资源来源与操作能力契约已在 `backend-architecture.md`、`data-contracts.md` 与 `components.md` 中同步（只接受记录 ID、external 不支持另存为、保存前重新授权）。符号链接来源与路径越界的原生实测仍待执行——静态防护（越界拒绝、缺失源、目标覆盖、硬链接、锁定目标）已有真实临时文件测试覆盖，原生实测因符号链接创建特权未授予而受阻（见下）。

原生验证（2026-11-11，隔离 profile、生产 CSP 的嵌入式构建）：托管小文件经 `save_clipboard_item_file` 写入目标路径后内容与源一致，对已存在的目标再保存一次即被覆盖；托管记录按 Ctrl+S 会打开原生「另存为」对话框，经对话框保存后目标文件内容与记录一致；保存到已存在的目标会弹出「确认另存为」确认框，确认后内容被替换；101 MB 外部引用记录的保存能力为 external，按 Ctrl+S 只出现「外部引用暂不支持另存为」提示且不弹对话框；删除托管副本后能力变为 missing，提示「源文件已丢失或不可用」且不弹对话框。符号链接实测受特权阻塞：2026-11-11 已开启 Windows 开发者模式，但当前进程令牌创建于开启之前，`SeCreateSymbolicLinkPrivilege` 在重登录前不生效（`whoami /priv` 与 `mklink` 实测均拒绝），该项保持未验证，重登录后可用同法补验。

## P1：预览可靠性与测试可信度

### F07 — Markdown 图片与隐私策略（Confirmed / Low）

- [x] 使 Markdown 远程图片的展示符合生产 CSP 和隐私策略。
  - [x] 为被策略阻止的远程图片显示清晰占位/说明，保持本地及已支持图片正常展示。
  - [x] 若提供按需加载，先定义用户授权、受控资源获取和缓存策略；不得直接放宽全局 CSP。（本次不提供按需加载，条件性获取/缓存设计不适用；CSP 未变。）
  - [x] 在真实桌面验证占位、本地图、恶意 URL 拒绝及无后台追踪请求，补齐中英文文案。

定位：Markdown 渲染器、`MarkdownPreview.svelte`、`tauri.conf.json`。jsdom 通过不能替代桌面 CSP 验证。

实现/验证进度：渲染器直接将远程图片转换为中英文占位文本，不生成 src/srcset 或远程加载节点；保留 asset 协议及无凭据/端口的 asset.localhost 图片，拒绝危险协议。9 项真实组件测试通过（含语言切换及伪造域名），类型检查和前端构建通过。桌面验证（2026-11-11，隔离 profile 的 v1.8.5 发布构建，UIA 驱动真实窗口）：中英文场景下远程/HTTP/伪造 asset.localhost.evil/data: 图片全部渲染为对应语言占位文本，无任何 `<img>`；本机 `http://127.0.0.1` 上的请求记录器在整个会话收到零请求（网络层证明无后台追踪）；storage 内真实 PNG 经 asset 协议在详情预览渲染为可见像素；证据（截图 + UIA 文本 + 探针记录）在本地 `code-auditor/result/`（git 忽略），过程记录见 `docs/NATIVE_VERIFICATION.md` Item 6。

### F09 — 有界命令测试超时调查（Suspected / Low）

- [x] 定位全量运行失败、独立运行通过的超时原因。
  - [x] 先核对近期修复与当前测试，避免重复修改；在空闲及可控负载下重复运行并记录执行及退出结果。
  - [x] 区分夹具启动成本、输出处理和生产执行预算，确认是测试波动还是真实命令缺陷。
  - [x] 按结论修正夹具或实现，保留生产超时、输出上限与取消保护，不以放宽生产限制换绿灯。
  - [x] 在匹配平台测试及最终集成检查中复核；无法复现时记录范围与未确认根因。

定位：`src-tauri/src/platform/bounded_command.rs`。独立复跑通过不是问题根因已解决的证据。

调查进度：在 39603748 的当前测试二进制复跑 10 次空闲、5 轮每轮 8 个并发进程（40 次），全部通过。空闲完整测试耗时 705–729 ms（包含故意 stall 的 600 ms 超时）；并发观测耗时 1058–2322 ms 包含顺序等待回收，不能解释为单个正常助手启动耗时。日志为本地 f09-idle/load-*，尚无根因证据，未修改生产 600 ms/3 s 预算、取消与输出上限；F09 保持未确认，最终全量复核仍待执行。

复现记录（2026-11-11）：在 41d37415 之后的树上，全量 `npm run verify` 的 Rust 套件中 `output_success_overflow_timeout_and_stop_are_bounded` panic 于 `TimedOut: helper cancelled or timed out`（1179 通过 / 1 失败），同一二进制随后单独复跑 3 次均在 0.7 s 通过。失败只在整套测试负载下出现，仍不能归因到夹具启动成本、输出处理或生产预算中的某一项；未改动生产超时与取消保护。

根因与修正（2026-11-11，8f85f6d0 上复现第二次）：600 ms 生产预算从 spawn 前起算且包含子进程完整启动；夹具以 `current_exe()` 重新启动整个测试二进制，其启动成本随全量套件负载波动，可在产出任何输出前耗尽预算——失败点始终是首个 `normal` 用例（`bounded_command.rs:299`），两次全量复现 + 40 次独立复跑通过支持该归因。修正：预算参数化为私有 `bounded_output_within`，生产 trait 语义不变（仍 600 ms）；仅夹具启动敏感的 `normal` 用例改用 5 s 测试预算，`stall` 超时、stop 取消与 overflow 上限用例继续使用真实 600 ms 预算证明有界性；生产超时、输出上限与取消保护未放宽。聚焦复跑 3 次通过，最终集成检查在 V03 复核。

最终集成复核（2026-12-28，最终集成验证 HEAD 75a483dc，Windows）：`npm run verify` 全量工作区测试中 `platform::bounded_command::tests::output_success_overflow_timeout_and_stop_are_bounded` 通过（主库 1213 passed / 18 ignored），未复现超时；生产 600 ms 预算、取消与输出上限未改动。

## 能力重新评估（2026-11-08）

竞品证据说明某种工作流值得考察，不能单独证明本产品需要引入。此前 E03/E04 将候选收益直接写成实施义务，现按已有覆盖、需求证据和维护成本收缩范围。以下暂缓决策不代表功能已实现，也不勾选为完成。

### E03 — 整理、模板与键盘复用：暂不新增独立系统

- **独立片段集合：暂不引入。** 收藏、标签和保存搜索已覆盖基础整理与召回；保存搜索包含查询、类型/收藏、标签、来源、相对日期和排序。另建集合会增加重复状态、迁移、备份及入口维护。只有出现现有方案无法满足的具体层级、手动排序或分享工作流，再评估独立集合。
- **确定性模板变量：暂缓。** 当前没有重复填写变量的实际任务证据。即使不执行脚本，仍需承担变量语法、输入校验、预览、撤销和投递一致性成本。先取得真实重复任务与普通保存文本无法解决的原因，再决定最小变量范围；不列为本轮实施项。
- **键盘可发现性：按具体缺口评估。** 当前已有快捷键设置、列表选择、复制、收藏、标签、筛选和搜索入口，卡片操作已有标题与无障碍标签。尚无证据证明需要新增统一入口或普遍增加快捷键。只有复现某个常用动作难以找到或无法通过键盘完成时，单独提出提示或入口修复，并验证焦点和冲突；本轮不预设开发任务。

证据定位：`src/lib/utils/settings/saved-searches.ts`、`src/routes/+page.svelte`、`src/lib/keyboard-registry.ts`、`src/lib/components/card/CardActions.svelte`。这些证明现有代码覆盖，不等于所有原生键盘交互已验收；原生验证仍归 V01。

### E04 — 检索增强：暂缓拼音与错字容错，避免重复已有能力

- **中文片段与多关键词匹配：已有实现，不新增同名“模糊检索”。** 当前采用小写化的 1–3 字符 ngram 和多词 AND 查询；这不等于编辑距离纠错或拼音检索。
- **拼音检索：暂缓。** 需要具体的拼音输入失败样例与使用频率依据；同时评估多音字、缩写及误匹配成本。
- **错字容错：暂缓。** 需要代表性的失败查询与期望结果，先区分输入错误、内容缺失、OCR 错误和索引问题，避免用放宽匹配掩盖缺陷。
- 如出现真实检索问题，先用对应规模的数据测量现有命中、延时、索引体积及更新成本，再决定修复或单项增强。10k/100k 数据集按实际规模选择，不把基准测试自动转化为算法开发义务；文档中的性能目标不作为实测结果。
- 若后续引入单项增强，须比较现有基线，明确排序及误匹配边界，并验证分页、缓存、增删改、OCR 与索引恢复一致性。

证据定位：`docs/SEARCH.md`、`src-tauri/src/search/schema.rs`、`src-tauri/src/search/query.rs`、`src-tauri/src/search/index.rs`。竞品报告未提供当前产品的失败查询或独立性能测量，不能据此认定增强必要。

## P1：现有操作的能力反馈

### E05 — 收缩为具体失败入口的解释与一致性

保留理由：F06 已证实外部文件的另存为存在能力与入口不一致，属于现有操作可靠性问题。复用已实现的 available/external/missing 预检及平台支持信息，不新建通用能力框架，不全量扫描资源或依据过期预检替代后端实际操作校验。

- [ ] 复核现有操作是否仍有无反馈退出或误导入口，只处理有明确复现的缺口。
  - [x] 结合 F06 验收外部/托管/缺失源的实际提示；核实 `saveItem` 缺少 `resourcePath` 时提前返回是否能由可见入口触发，确认后再修复。
  - [ ] 结合 V01 核对平台粘贴降级及不支持原因是否传达给用户；只为已证实遗漏的入口补充反馈。
  - [ ] 对实际修改验证中英文提示、键盘入口和跨窗口状态；未实测的平台保持未验证，不重复执行 F06/V01 已有验收。

证据定位：`src/routes/+page.svelte` 的 `saveItem`、`src-tauri/src/commands/files/clipboard.rs`、`src-tauri/src/platform/platform_info.rs`。预检已有实现，其原生验收归 F06；本项不重复列为新增功能。

修复进度：已用真实主页面测试复现 materialization 返回无 resourcePath 时，点击可见另存为入口没有反馈；移除路径提前返回，统一进入记录 ID 绑定的能力预检。4 项相关测试通过（新增用例修复前失败、修复后通过），类型检查 0 错误、1 项既有测试夹具警告。子项 1 已由 F06 原生验证覆盖：托管文件保存对话框、外部引用「暂不支持另存为」与缺失源「源文件已丢失或不可用」提示均已实测（2026-11-11）。2026-12-28 源码复核确认单条粘贴恢复失败原因被统一吞为 `pasteRestoreFailedCopied`，且 `capabilities.quickPaste` 未在设置面板使用；已补平台阻塞原因映射（辅助功能权限、Wayland/不支持桌面）、无目标时按 `quickPaste` 能力区分降级提示、批量粘贴无目标时不支持原因提示，并在 Keyboard 设置面板显示 `quickPasteUnsupported` 说明。相关 50 项前端测试通过（clipboard-paste、bulk-paste、KeyboardSettingsPanel、locales），中英文提示与 Keyboard 面板能力说明由测试覆盖。平台粘贴降级原生验收仍待 V01：可触发降级的路径属于 macOS 辅助功能权限或 Linux Wayland/不支持桌面，本机 Windows 无法复现；且当前运行中的用户安装版占用剪贴板与全局热键，本会话不能在不干扰真实历史和焦点的情况下执行粘贴原生实验。跨窗口状态与完整键盘入口已在 2026-12-29 V01 隔离原生复核中覆盖（见 `docs/NATIVE_VERIFICATION.md` Item 2），但平台降级路径仍无 Windows 复现条件，子项 2/3 与父项不勾选。

## P1：同步 v2 收口

### S01 — V2-1 命名空间轮换 failure-injection 实机烟测（已完成）

- [x] 在 rustfs 上覆盖命名空间轮换的取消边界：mid-materialize、mid-publish、after pointer、mid-delete、mid-repoint。
  - [x] 让 materialize 与旧对象删除循环响应 `CancellationToken`（`commands/sync/mod.rs`），取消后不发布半成品命名空间、不无界删除旧对象。
  - [x] 在 `sync/v1/s3_smoke.rs` 新增 `CancelAfterDownload`、`CancelAfterDelete`、可清理新前缀的 `RotationFixture` 与 5 项 failure-injection smoke，断言旧命名空间/墓碑/本地配置提交顺序与可重试状态。
  - [x] 将 `.github/workflows/sync-s3.yml` 的精确计数守卫从 11 更新为 16，并同步 `docs/SYNC_V2.md`、`docs/SYNC_V1.md` 与后端参考。

完成证据（2026-12-28）：`scripts/sync-s3-test.ps1` 本地 rustfs 1.0.1 上 `sync::v1::s3_smoke` 16 passed / 0 failed（79.06 s）；`commands::sync::` 24 passed。CI 计数守卫已更新为 16，远端 workflow 需下次推送后确认。V2-2（真实 S3 CI matrix）此前已完成。

### S02 — V2-3 WAN 中断与原生退出时序证据（已完成）

- [x] 在带延迟/丢包的远端端点运行现有 smoke 与取消套件，并测量活动传输中的原生退出时序，把结果记录到 `docs/SYNC_V1.md`。
  - [x] 记录测试环境、注入方式、耗时与失败恢复结果；若无法自动化，记录可复现的手工步骤并至少执行一次。
  - [x] 区分确定性 publication-boundary 取消与真实 WAN 中断/进程退出，不把前者当作后者证据。

定位：`docs/SYNC_V2.md` V2-3、`docs/SYNC_V1.md` Cooperative cancellation、`scripts/sync-s3-test.ps1`。需要真实延迟/丢包链路与原生进程退出测量，不能以本地 rustfs 确定性取消测试替代。

完成证据（2026-12-28）：新增 `scripts/sync-wan-proxy.mjs`（无依赖 loopback 明文 HTTP S3 代理，支持逐 chunk 延迟、限速、PUT 丢弃计数/字节与状态文件）。Windows 11 Pro、嵌入式 debug 构建（`npx tauri build --debug --no-bundle`）、隔离 profile、本地 rustfs 1.0.1、600 条合成数据：`--delay-ms 20` 下取消 smoke 1 passed（15.25 s）与 5 项 rotation 取消边界 5 passed / 0 failed（57.37 s）；`--drop-put-count 4 --drop-after-bytes 65536` 时 snapshot PUT（416,519 bytes）4 次在 65,536 bytes 处断开（单次 drop 曾被传输层透明重试吸收），`MAX_SEND_ATTEMPTS` 耗尽并记录 `[auto-sync] failed: streaming upload failed`，远端仅 `namespace.json`、本地 600 items / outbox 0 / 无 head cache，恢复链路后 1,668 ms 发布完成、设备 B 2,176 ms 收敛 600 items；`--throttle-kbps 64 --status-file` 下 snapshot PUT 转发 130,338 / 416,397 bytes 时关闭主窗口，进程 153 ms 退出（空闲基线 159 ms），远端仅 `namespace.json`，重启后 1,490 ms 完成发布、设备 B 1,788 ms 收敛。结果与局限已记录在 `docs/SYNC_V1.md`、`docs/SYNC_V2.md`、`docs/NATIVE_VERIFICATION.md` Item 3；loopback 代理不等同真实云 WAN，macOS/Linux 原生退出时序未测。

## P1：加密可携带备份

### E01 — 加密可携带备份 `.clipbackup`

保护脱离设备的备份文件；不承诺本地 SQLite/Tantivy/资源目录静态加密。格式与集成契约见 [ENCRYPTED_BACKUP_DESIGN.md](docs/ENCRYPTED_BACKUP_DESIGN.md)。

- [x] 交付显式加密的 `.clipbackup` 导出、预览与恢复，并保留旧版未加密 ZIP。
  - [x] 冻结并实现有界 CLIPENC2 编解码器与格式测试。
  - [x] 实现直接流式密文导出、密文 scratch 校验/两遍恢复、格式探测、可选 password IPC 与过期 scratch 保守回收。
  - [x] 接入前端服务、BackupPanel 密码/确认/校验流程、中英文文案与设置搜索关键字。
  - [x] Windows 原生验证恢复/UI（隔离 profile），并检查 scratch 与日志无合成秘密正文；macOS/Linux 保持未验证记录。

完成证据（2026-12-28）：Windows 11 Pro、嵌入式 debug 构建（`npx tauri build --debug --no-bundle`）和两个隔离 profile。源 profile 经真实 BackupPanel 创建 1,888 字节 `CLIPENC2` 备份；密文 ASCII 扫描、应用日志均不含口令或合成文本/文件秘密。空 profile 预览时错误口令显示本地化“口令错误或备份损坏”并清空口令且不显示恢复按钮，正确口令显示 3 条记录 / 2 资源 / 111 B，修改口令后预览与恢复按钮清空；恢复结果为 `3 imported, 0 skipped`，主窗口显示 `Records: 3`。恢复后的 SQLite 保留 3 行，文本一致、图片字节与原 PNG 相同、文件字节一致，文件的 `metadata_json`/`text_content` 路径重映射到新 `backup-<uuid>-N` 资源；验证/恢复期间 scratch 仅含 `.clipboard-backup-scratch`（28 字节）与密文 `backup.cipher`（1,888 字节）且无合成秘密，操作后零 scratch、零 `.clipboard-restore-*.tmp` / `.clipboard-export-*.tmp`，日志无秘密。后端/前端测试覆盖旧 ZIP 兼容、篡改、截断、追加、取消与目的地保护；旧版 ZIP 未在本次原生运行中重复创建，macOS/Linux 未验证。证据副本保存在本地被忽略的 `.tools/encnative-evidence/`，过程见 `docs/NATIVE_VERIFICATION.md` Item 7。

## P2：审计验证缺口与依赖维护

### G01 — 文档与仓库治理

- [x] 统一文档单一事实源并归档过期 v1.8 记录。
  - [x] 将 `V1_8_IMPLEMENTATION.md`、`V1_8_FOLLOWUP.md`、`PERFORMANCE_V1_8.md` 移入 `docs/archive/`，更新 `docs/AGENTS.md`、后端参考与 README 文档索引。
  - [x] 在 `docs/RELEASE.md` 明确 `core` 主线和短生命周期 `vX.Y.Z` 分支模型、同名分支/标签歧义、1–2 周补丁节奏与功能集中到下一 minor（如 v1.9.0）。
  - [x] 本地清理：开发分支重命名为 `v1.9.0` 消除与 `v1.8.8` tag 的同名歧义；`refs/backup/*` 先打包保留到本地忽略目录再移除；`.worktree-logo` 含用户未提交改动保持不触碰。
  - [x] 远端旧分支删除与本地提交/标签推送需用户确认后执行（本会话不主动 push）。（2026-12-29 经用户确认执行，见下方发布历史重写与 PR #1 合入记录）

### V01 — 原生与跨平台证据补齐

平台范围（2026-11-17）：本机仅有 Windows、无 macOS/Linux 设备与 GUI 会话。本轮原生验证只在 Windows 收口；macOS/Linux 专属路径继续按 F02 第 81 行、F06 第 121 行的口径记为「无环境未验证」的证据缺口（不是缺陷，亦不以 Windows 绿灯代替）。F08 已决策不做，不纳入证据复用。

- [ ] 对关键链路建立隔离原生验证记录，优先复用 F02/F06/F07 的 Windows 证据，避免重复执行。
  - [ ] 验证文本、富文本、图像及多文件采集/复制/粘贴的格式保真（Windows）。
  - [x] 验证多窗口、焦点、快捷键、窄窗口与主题，补充键盘/屏幕阅读器检查（Windows）。
  - [x] 验证备份恢复、可选 S3 同步和删除后的派生数据处理；不操作用户真实数据库或做激进远端 GC（Windows）。
  - [ ] 使用正常本地配置验证安装/升级路径，记录缺失环境和未覆盖项；禁止本地 extreme-release 构建（Windows）。
  - 非本轮范围：macOS/Linux 平台专属路径验证（无设备/CI 无 GUI 会话，保持未验证记录，不勾完成）。

V01 证据（2026-12-28）：备份恢复见 E01 与 `docs/NATIVE_VERIFICATION.md` Item 7；可选 S3 同步见 S01/S02 与 Item 3；删除后的派生数据见 `docs/NATIVE_VERIFICATION.md` Item 8（隔离 profile 经 Storage 按类别永久删除图片：活动/回收站记录、OCR 级联、search_outbox、资源与 preview 文件、搜索索引结果均清理，保留文本可检索）。主题/宽度矩阵 9 场景已完成（Item 4），UIA 无障碍树已抽查（Item 2）。

V01 补充证据（2026-12-29，Windows 11 Pro，干净 `core` @ 8cd22aa6 的嵌入式 debug 构建，隔离 temp profile + `WEBVIEW2_USER_DATA_FOLDER`，详见 `docs/NATIVE_VERIFICATION.md` Item 2）：主窗口、设置窗口与 320 px 浮窗三个真实窗口之间的设置和条目状态实时同步已实测；并发设置 patch 合并不丢字段；唯一隔离全局热键 `Ctrl+Alt+Shift+F9`/`F10` 经系统按键注入可显示/隐藏主窗口与浮窗并交接焦点；浮窗 Escape 隐藏后焦点回主窗口；设置窗口打开聚焦、关闭后焦点回主窗口；详情对话框 Tab 焦点陷阱、Escape 两级关闭并返回卡片焦点；主/浮窗 Tab 顺序、搜索/筛选/选择/收藏/详情查找/批量选择/工具栏下拉键盘入口已用 CDP 键盘事件验证；主窗口、浮窗与设置窗口的无障碍树含命名 tab/tablist/textbox/listbox/option/button/switch/close 控件。已记录观察项：工具栏与浮窗 tablist 的未激活 tab 为 `tabindex=-1` 且未实现 Arrow/Home/End 导航（筛选切换仍可用 Alt+1..6 快捷键）；收藏条目在浮窗执行删除动作会显示通用删除失败提示，与主窗口隐藏删除按钮及后端收藏保护一致。四格式剪贴板（第 231 行）、安装/升级（第 234 行）仍因当前用户安装版占用 OS 剪贴板/全局热键且未执行隔离安装升级而保持未验证；因此 V01 父项保持未勾选。

### V02 — 依赖公告可达性与维护

- [x] 复核 4 个 npm advisory 及 Rust 依赖风险，按可达性处理。
  - [x] 核对 GHSA-pfhg-q3qv-9q6r、GHSA-27mw-82g8-phjj、GHSA-pxg6-pf52-xh8x、GHSA-gcqx-w48m-w2h4 对当前版本的适用性。
  - [x] 追踪静态桌面中的 server/enhance/prerender/cookie/deepmerge 调用与不可信输入，记录可达或不可达证据。
  - [x] 对当前 Cargo.lock 执行适当 advisory 检查，区分运行/构建/测试依赖。
  - [x] 对确有必要的依赖更新逐项验证兼容性；未证明可利用的扫描结果不包装成已确认产品漏洞。
  - [x] Rust edition 从 2021 升级到 2024（src-tauri 两个 crate）：迁移 unsafe 块、`unsafe extern` 块、`expr_2021` 宏片段与 let-chains，格式随 Style 2024 重排，完整 `npm run verify` 通过；macOS/Linux cfg 代码仅过 rustfmt 语法检查，最终验收归属匹配的 CI jobs。

复核证据：[依赖可达性](docs/DEPENDENCY_REACHABILITY.md) 的「2026-12-28 当前锁文件复核」记录：`npm audit` 0 漏洞（info/low/moderate/high/critical 全 0），历史 4 条 npm advisory 随 SvelteKit 3 升级消除；cargo-audit 0.23.0 扫描 779 个锁文件依赖，0 条漏洞、9 条 informational 警告（6 unmaintained、1 unsound glib 0.18.5 Linux 平台边界、2 yanked）。ZIP 9.9.0 与 lru 0.18.5 的旧公告已闭合，Tantivy 0.27 `BlockCache` 无 `pop` 调用；ort 2.0.0-rc.15 无当前公告；bincode 2.0.1 维持替换评估决策；chrono/chrono-tz 新 unmaintained 警告记录为维护跟踪。未新增忽略项，不把扫描警告包装成产品漏洞；最终固定 HEAD 验证归 V03。

### V03 — 最终树集成验收

- [ ] 在本轮实际修复完成后的固定 HEAD 上运行最终验收。
  - [x] 记录分支、HEAD、工作区和锁文件状态，避免复用历史快照测试作为最终树结论。
  - [x] 确认格式扫描范围；对 `.openidea/changelists.json` 的阻断记录处理结论，不擅自格式化用户 IDE 文件。
  - [x] 按仓库流程运行一次 `npm run verify`，处理真实失败并记录跳过的验证。
  - [ ] 将直接实现证据、相关测试与原生/平台验证记录到对应子项；只勾完整验收的任务。
  - [x] 如后续另行发布，先对最终树运行 format/check/lint gate；格式修改单独提交，发布文档生成后复查 Prettier。此清单本身不触发发布。

V03 复核记录（2026-12-28，最终验证树 @ 094bef0b，Windows）：固定 HEAD 工作树干净、`src-tauri/Cargo.lock` 与 HEAD 一致且所有 Cargo 门禁命令带 `--locked`。首次完整 `npm run verify` 因 B 盘空间耗尽导致 rustc 输出失败（清理本包 12.3 GiB 旧构建产物后重跑），随后 clippy 在 `export/backup/codec.rs:514` 报测试辅助返回值 `clippy::type_complexity`，以 `DecodedPayload` 类型别名在 094bef0b 修复。在 094bef0b 上复跑 `npm run verify` 退出码 0：Prettier 与 rustfmt 通过；Vitest 114 passed | 1 skipped（988 passed | 1 skipped；跳过项为需 `CLIPBOARD_BENCHMARK=1` 的 `history-performance.test.ts` 性能测试）；`svelte-check` 496 files、0 errors、1 既有 warning（`DetailPanel.probe.svelte`）；Vite build 成功；Rust 主库 1246 passed / 23 ignored、integration 8 passed、search_bench 0 passed / 3 ignored、`clipboard-sync` 87 passed / 3 ignored、doc tests 0；workspace Clippy `-D warnings` 通过（保留 manifest `unused dependency keyring-core` 警告，未改依赖）。F09 `bounded_command` 用例在本次全量负载下通过。随后只提交本 TODO 记录，不改代码树；F06 符号链接原生实测、E05 平台粘贴降级、V01 四格式剪贴板/双窗口焦点快捷键/安装升级、大文件复制原生性能与 OCR 空闲卸载内存复核仍按各条目记录为环境或平台缺口，V03 父项保持未勾选。

V03 复核记录（2026-12-29，最终验证树 @ 8cd22aa6 + 本轮仅 `TODO.md`/`docs/NATIVE_VERIFICATION.md` 文档变更，Windows）：工作树无代码改动，`src-tauri/Cargo.lock` 与 HEAD 一致，`npm run verify` 退出码 0（日志 `.tools/roadmap-verify-final.log`）：Prettier 与 rustfmt 通过；Vitest 114 passed | 1 skipped（988 passed | 1 skipped，仍为 `history-performance.test.ts` benchmark 跳过）；`svelte-check` 496 files、0 errors、1 既有 warning（`DetailPanel.probe.svelte`）；Vite build 成功；Rust 主库 1247 passed / 23 ignored、integration 8 passed、search_bench 0 passed / 3 ignored、`clipboard-sync` 87 passed / 3 ignored、doc tests 0；workspace Clippy `-D warnings` 通过（保留 manifest `unused dependency keyring-core` 警告）。随后仅提交本轮文档/验证记录，不改代码树。F06 符号链接原生实测、E05 平台粘贴降级、V01 四格式剪贴板/安装升级、大文件复制原生性能与 OCR 空闲卸载内存复核仍按各条目记录为环境或平台缺口，V03 父项保持未勾选。

## 已授权追加：文件复制性能优化

- [x] OCR 引擎空闲卸载：worker 空闲轮询调用 `release_idle_memory`，PP-OCR 会话按 `ocr.idleReleaseSecs` 配置释放（立即/30s/1m/3m/5m/10m 默认/永不），下次识别重建（2026-12-01 授权）。实现证据：`src-tauri/src/ocr/engine.rs`（trait 默认 no-op）、`src-tauri/src/ocr/ppocr.rs`（`should_release_session` 纯函数 + `OCR_IDLE_RELEASE_NEVER` 哨兵）、`src-tauri/src/ocr/worker.rs`（空闲时钟接线）、`config/types.rs`/`store.rs`/`commands/ocr.rs`（设置契约 + getter 归一化）、`OcrSettingsPanel.svelte`（七档下拉 + i18n 三件套 + settings-search）。`cargo test --lib ocr::` 50 项、`config::` 106 项通过；面板生命周期测试 10 项通过（含保存往返与失败回滚）；workspace Clippy `-D warnings` 与 rustfmt 无漂移。
- [x] 复用采集时的 SHA-256 判断原文件是否仍匹配快照，快速路径只读取原文件；缺失、无效或与托管文件名不符的哈希保留双文件字节比对。
- [x] 将 `copy_clipboard_item` 与 `copy_clipboard_item_files` 的数据库读取、文件解析和剪贴板写入放到后台线程池，保持前端参数与结果契约。
- [ ] 在隔离原生环境测量大文件复制时的界面响应与实际粘贴时序。

实现证据：`item_operations.rs` 校验每文件哈希与托管路径身份，继承原路径使用当前请求记录的哈希；原文件读取限定为打开时的长度加一个 EOF 检查字节。2 项新增 Rust 回归验证同长度内容修改后的副本回退、旧记录兼容及 Windows 副本禁止打开读取时的快速比对；文件命令 37 项、相关前端 36 项测试通过。快速路径信任采集/同步校验后发布的托管内容，不在每次复制时重新扫描副本完整性；原生性能未测量。

集成验证（2026-11-09）：上述代码变更完成后，`npm run verify` 退出码 0；904 项前端测试、1180 项 Rust 主库测试、其余工作区测试、类型检查、前端构建、格式检查及 Clippy 通过。1 项前端测试跳过、1 项既有类型检查警告及 Rust 忽略项不作为原生验收证据；随后仅补充本条验证记录并复查文档格式。

## 已授权追加：用户价值改进（2027-01-01 确认）

来源：按真实用户价值重审的体验清单（7 项 P0、26 项 P1、P2 与暂缓项），用户于 2027-01-01 确认按推荐默认值全部处理。Windows-only 验证口径；macOS/Linux 专有项保持延后。

### P0（全部完成）

- [x] 1. Enter 默认粘贴到上一应用，保留复制入口并修正中文标签/引导/文档；quickPaste 分支补 editable 守卫。证据：`b786468e`。
- [x] 2. 搜索框/详情编辑区的原生复制与 Ctrl+D/G/E/T/S 不再被全局条目快捷键劫持。证据：`1473ce30`。
- [x] 3. 浮窗左键默认复制并粘贴，成功后自动收起；Alt+V 在浮窗可见时收起。证据：`c1ca048c`。
- [x] 4. OCR 开箱流程：无引擎不入队/不制造失败，详情页本地化提示与设置入口；失败原因本地化、重试与设置入口；装/切引擎后自动补排历史缺失与引擎不可用失败任务。证据：`134f9e03`。
- [x] 5. 超限文本按 UTF-8 边界截断保存并标注「已截断」；纯 HTML/RTF 无纯文本时保留富文本并提取可读纯文本回退。证据：`f52383cc`。
- [x] 6. 回收站永久删除（单条/批量）前确认并写明不可恢复；恢复失败文案改为恢复失败。证据：`30f7ba65`。
- [x] 7. 仅本地模式说明补全同步/连接测试/OCR 下载/更新检查，错误文案本地化与面板内联提示。证据：`c59b39ff`。

### P1

- [x] 8. 浮窗搜索 + 键盘导航（复用后端搜索、防抖、IME 守卫、↑↓/Home/End/Enter 粘贴、空搜索时 1–9 直接粘贴、分页、浮窗风格门禁）。证据：`src/routes/float/+page.svelte`、`src/routes/float/float-page.test.ts`（26 项通过）、`npm run check` 通过。
- [x] 9. 搜索框 IME 组合态守卫（组合期间不搜索/不弹建议）。证据：`13e1002d`。
- [x] 10. 搜索命中片段与高亮（含 OCR 命中行）。证据：`src-tauri/src/search/snippet.rs`、`storage/search_repository.rs::get_search_match_sources`、`commands/clipboard/operations/listing.rs::attach_search_matches`；`src/lib/components/card/ClipboardCard.svelte` 与 `src/routes/float/+page.svelte` 展示字段标签与高亮；后端 `snippet::tests`（5）、存储与列表相关测试、前端 `ClipboardCard`/`float-page`/`card-height`/`mapping`/`highlight-terms`（43 项）与 `npm run check` 通过。
- [x] 11. 纯文本粘贴键盘入口（非编辑态快捷键，复用 plain 粘贴与失败回退）。证据：`keyboard-defaults.json` 新增 `plainPaste: ["Ctrl+Shift+V"]`，`src/lib/keyboard-registry.ts`/`settings-search.ts`/三语 i18n/`keyboard-actions.ts` 接入非编辑态分支并复用入口 `plainPaste`（`pasteClipboardItem(item, "plain")`）；`keyboard-actions.test.ts`、`main-plain-paste.test.ts`（真实主路由派发与搜索框原生回退）、`clipboard-paste.test.ts`、后端 `keyboard::config::tests` 全部通过。
- [x] 12. 浮窗图片缩略图与 Space 轻量预览。证据：`src/routes/float/+page.svelte` 行内 `.float-row-thumb`（`previewPath || resourcePath`，懒加载与失败图标回退）和 `.float-preview` 轻量预览（Space 开关、方向键跟随、Esc/按钮/遮罩关闭且先于隐藏浮窗、输入框/非行按钮保留原生 Space）；`src/routes/float/float-page.test.ts`（30 项）与 `npm run check` 通过。
- [x] 13. Windows 图片条目复制同时写入 CF_DIB/CF_BITMAP（并保留现有文件引用）。证据：`platform/windows/bitmap.rs` DIB 编码与 `platform/windows/write.rs::write_clipboard_files_and_optional_image` 在 `CF_HDROP`/路径文本/标记之外写入 `CF_DIB` 与 `CF_BITMAP`（解码或准备失败回退仅文件写入），`item_operations::CopyContext` 同时登记文本与图片自触发哈希并在失败时回滚；`platform::windows::tests`（35 项通过，DIB 编码/往返、真实 GDI 句柄、坏图拒绝）及真实剪贴板用例已加入但受 `CLIPBOARD_ALLOW_REAL_CLIPBOARD_TEST` 门控（本地因运行中实例占用剪贴板未运行，由 Windows CI 覆盖）、`item_operations::tests`（11 项通过）通过。
- [x] 14. 文本转换补齐常用项 + 失败明确报错且不写剪贴板 + 转换并粘贴与详情入口。证据：`src-tauri/src/content/transform.rs` 新增 `jsonCompact`/`stripHtml`/`stripMarkdown`/`removeBlankLines`/`sortLines`/`dedupeLines`/`timestamp`，JSON 保留键序与数字字面量，Base64 解码支持 URL-safe / 缺省填充 / 空白并要求 UTF-8，`TransformOperation::apply` 返回 `TransformError` 且 `commands/system.rs::transform_text` 透传错误；`content::transform::tests`（25 项）与 `commands::system::tests`（6 项）通过；`src/lib/utils/content/text-transforms.ts` 定义 16 项主菜单与 6 项「更多」嵌套项；`src/lib/services/clipboard.ts::transformClipboardItemTextAndPaste` 失败不写剪贴板、不触发粘贴，成功后复用 `pasteToPreviousApp`；卡片右键复制 / 粘贴子菜单、`ContextMenu` 递归嵌套子菜单与详情面板操作行入口已接入；`clipboard-transform.test.ts`（10 项）、`main-transform.test.ts`（4 项）、`DetailPanel.test.ts`、`AppContextMenu.test.ts`、`clipboard-paste.test.ts` 共 89 项及 `npm run check` 通过。
- [x] 15. Windows 采集事件驱动（AddClipboardFormatListener/WM_CLIPBOARDUPDATE，保留轮询兜底）+ 单次持锁读多格式。证据：`platform/windows/monitor.rs` 消息专用窗口注册 `AddClipboardFormatListener` 并处理 `WM_CLIPBOARDUPDATE`，1s `WM_TIMER` 安全轮询；监听注册失败退回 300ms 消息定时器，窗口或定时器失败退回独立轮询线程；自触发检查在一次开锁内同时读取标记与文本。`platform/clipboard_snapshot.rs::ClipboardContents` 与 `PlatformClipboard::read_clipboard_contents`（`platform/windows/snapshot.rs` 覆写）在单次 `OpenClipboard` 锁内读取文本、CF_HTML/SourceURL、RTF、DIB 或 HBITMAP 与 CF_HDROP，关闭后再解析与编码 PNG；各格式读取拆出 `*_locked` 辅助函数；`ClipboardSnapshot::read` 改用该入口并保留截断、富文本丢弃与序列重试。`platform::windows::monitor::tests::message_window_registers_clipboard_listener_and_closes`、`platform::windows::tests::monitor_starts_and_stops`、`platform::windows::` 56 项及 `platform::clipboard_snapshot::tests` 5 项通过；真实剪贴板往返测试补充单次多格式读取与标记+文本断言但受 `CLIPBOARD_ALLOW_REAL_CLIPBOARD_TEST` 门控（本地未运行，由 Windows CI 覆盖）；Clippy（含已知基线例外）无新增告警。
- [x] 16. 捕获跳过/失败原因轻量可见（不弹窗、不显示原文、可关、可跳设置）。证据：`src-tauri/src/state.rs::CaptureSkipReason`/`skip_reason` 区分暂停、忽略应用、敏感内容；`src-tauri/src/commands/capture/notice.rs::CaptureNoticeEmitter` 只发送 `capture-notice` 的 `{reason}`（7 类固定原因，不含原文、来源应用名或原始错误），连续同因去重、任一成功保存后重置；`commands/capture/worker.rs` 接入各跳过/失败分支（自触发跳过保持静默），Windows 打开剪贴板失败经 `ClipboardContents.read_failed`/`ClipboardSnapshot.read_failed` 归为 `clipboardUnstable`。前端 `src/lib/services/capture-notice.ts`、`src/lib/components/common/CaptureNotice.svelte` 与 `src/routes/+page.svelte` 在工具栏下方渲染非模态提示条（`role=status`、可关闭、按原因跳转 `capture_privacy`/`capture`/`storage_paths` 设置、`clipboard-item-added` 清除），三语 i18n 与 `types.ts` 同步。测试：`commands::capture::notice::tests` 4 项、`state::tests::skip_reason_prefers_pause_then_ignored_app_then_sensitive_text`、`platform::clipboard_snapshot::tests` 6 项、`commands::capture::worker::tests` 5 项通过；前端 `capture-notice.test.ts`、`CaptureNotice.test.ts`、`main-capture-notice.test.ts`、`locales.test.ts` 共 17 项与 `npm run check` 通过；未做原生窗口渲染验收。
- [x] 17. 定时暂停 15/30/60 分钟持久化 + 托盘/主窗暂停状态可见 + 仅忽略下一次复制。证据：共享 `privacy::PauseControl` 统一暂停/定时截止/单次忽略状态；`privacy.pauseUntilMs` 与 `privacy.paused` 由 `ConfigStore::set_privacy_pause` 持久化，启动与 `sync_with_config` 清理过期/陈旧截止；`commands/config/misc.rs` 新增 `pause_privacy_for`（严格 15/30/60）、`set_skip_next_capture` 与精确截止匹配的到期恢复；`platform/ui/tray.rs` 增加定时暂停子菜单、暂停至本地时间标签与忽略下一次复制勾选项；`commands/capture/worker.rs` 仅在真实外部复制通过隐私与自触发检查后消费一次并发出 `skippedOnce` 提示；主窗 `Toolbar.svelte` 状态芯片与倒计时、`SensitiveContentSettingsPanel.svelte` 控件/状态联动；`privacy::tests`（14）、`config`/`keyboard::config` 测试（79）、`state::tests`（38）、`commands::config::misc::tests`（17）、`platform::ui::tray::tests`（10）、`notice::tests`（5）、`worker::tests`（5）及前端 7 个测试文件（37 项）通过，`npm run check` 通过。
- [x] 18. 清空历史接入 UI（含回收站批量操作）+ 同步清匹配的系统剪贴板 + 默认关闭的定时自动清空。证据：后端 `platform/dispatch.rs` 新增 `clear_clipboard`/`clear_clipboard_if_sequence`，Windows 在 `platform/windows/clear.rs` 以剪贴板锁内序列号校验后 `EmptyClipboard`；`commands/clipboard/operations/clipboard_clear.rs` 按采集优先级（图片→文件→文本/链接）生成快照哈希并在序列一致且未 `read_failed` 时清空；`commands/clipboard/operations/delete.rs::clear_non_favorite_records` 按 `useRecycleBin` 软删（`deletedIds`）或硬删（`removedIds`），新增 `empty_recycle_bin`（含回收站内收藏），清空历史、清空回收站与 `permanently_delete_storage_kind` 成功后均清匹配的系统剪贴板；`storage/repository` 增加批量删除与内容哈希查询。`privacy.autoClearClipboardMinutes`（默认 0，仅 0/1/5/15/30）经 `ConfigStore`/`commands/config/misc.rs` 校验并持久化，`commands/config/privacy_auto_clear.rs::ClipboardAutoClearWorker` 每 500ms 轮询，新序列重置倒计时、序列守卫清空、清空后等待下次复制，接入 `lib.rs` 启动与 `shutdown.rs` 停机；默认关闭且不删历史/收藏，非 Windows 选项禁用并说明。前端 `StorageLimitsPanel.svelte` 新增清空历史/清空回收站卡片（按回收站模式切换确认文案、成功后刷新统计、失败/空结果反馈），`BulkBar.svelte` 在全选回收站条目时显示复制/恢复/彻底删除，`+page.svelte` 接入 `bulkRestore`/`bulkPermanentDelete` 并移除无调用方的 `clearHistory`，`SensitiveContentSettingsPanel.svelte` 新增自动清空选择，三语 i18n、`services/capture.ts` 与 `settings-search.ts` 同步。验证：Rust 聚焦 24 项与 `commands::config::` 127 项通过；前端新增/相关 4 个测试文件 28 项及 i18n/settings-search/capture/privacy-pause 6 个文件 39 项通过，`npm run check` 0 错误（1 个既有警告）；`rustfmt`/Prettier 通过；Clippy 在既有 `collapsible_if`/`manual_pattern_char_comparison` 基线例外下无新增告警；未做真实系统剪贴板的清空/自动清空运行验收。
- [x] 19. 工具栏标签筛选入口与已激活筛选可见/一键清除。证据：`src/lib/components/layout/Toolbar.svelte` 在来源/日期之后新增第三个标签筛选下拉（`tags`/`tagFilter`/`ontagfilter`，支持搜索、当前标签缺失时仍可选、空/无匹配状态、Escape 关闭并回焦），并为已激活的来源/日期/标签筛选提供 `.active` 样式与一键清除 `.filter-clear-btn`（清除后回焦对应开关，标签按钮显示当前标签名）；`src/routes/+page.svelte` 从既有 `listAllTags()` 刷新 `availableTags`，新增 `setTagFilter` 统一重置滚动与分页并供卡片标签芯片/工具栏/Escape 共用，重命名/删除标签时同步更新；三语 i18n 与 `types.ts` 新增 `tagFilter.*`、`sourceApp.clear`、`dateFilter.clear`。测试：`Toolbar.test.ts` 10 项与新增 `main-tag-filter.test.ts` 1 项通过，相关 `main-tag-colors`/`main-escape`/i18n 10 项通过，`npm run check` 0 错误（1 个既有 warning），`npm run build` 通过；用无头 Edge 预览 1000×700 与 730×600 检查第三个下拉/菜单/空状态渲染与对齐，窄宽度下既有筛选标签行按原设计横向滚动；未做原生 Tauri 窗口验收。
- [x] 20. 英文/上周/上月自然语言日期搜索统一前后端，并同步指南/README。证据：`src-tauri/src/search/date_parser.rs` 新增 `LastWeek`/`LastMonth` 与英文 `today`/`yesterday`/`this week`/`last week`/`this month`/`last month`（大小写不敏感、ASCII 词边界），中文补 `上周`/`上週`/`上月`/`上个月`/`上個月`；`src/lib/utils/search/date-query.ts` 新增 `extractDateQuery` 并采用同一短语表与完整日历范围（周一至周日、完整自然月），`history-filter.ts`/`demo-search.ts` 复用剥离短语后的关键词与日期范围，并与工具栏日期过滤取交集；`search/date_parser.rs`、`search/query.rs` 与新增 `search/index.rs::english_last_week_phrase_narrows_results_by_created_at` 共 43 项测试通过，`date-query`/`history-filter`/`demo-search` 40 项通过，`npm run check`（0 错误）与 `rustfmt`/Prettier 检查通过；指南与 README 已同步；仅单元测试，未做应用内原生搜索验收。
- [x] 21. 浏览/选择期间延迟清理（带最大延迟兜底）+ 清理后广播刷新 + 已删条目友好提示。证据：`src-tauri/src/commands/cleanup.rs` 新增 `CleanupDeferralPolicy`（`retry` 15 秒、`max_defer` 5 分钟）与 `CleanupDeferral::poll`，`any_window_visible` 通过 `run_on_main_thread` 与 1 秒有界等待检查 `main`/`float` 窗口 `is_visible()`（主线程繁忙时保守视为可见）；`CleanupWorker::start_with_options` 在每次到期清理前轮询延后，窗口隐藏后立即执行、持续可见达到最大延后时仍强制执行，清理后经 `on_deleted` 钩子记录并广播。仓储 `delete_older_than`/`enforce_capacity_limit`/`permanently_delete_expired` 改为 `DELETE ... RETURNING id` 返回被删 ID，`enforce_history_cleanup_with_policy` 返回 `HistoryCleanupOutcome { deleted_ids }`；定时 worker 与手动 `enforce_history_cleanup`（仍返回删除数量）都会把 ID 写入上限 4096 的 `CleanedHistoryIds` 并发送 `clipboard-history-invalidated`（`{deletedIds}`）刷新各窗口。新增 `was_clipboard_item_cleaned(id)` 命令；`item_operations.rs` 的 `CopyError` 增加 `NotFound`（Display 仍为 `item not found: {id}`，保留 CLI/API 404 映射）与 `Cleaned`，`copy_clipboard_item`/`copy_clipboard_item_files` 对登记为已清理的缺失 ID 返回 `{kind:"cleaned", message}`。前端 `services/clipboard.ts` 新增 `ClipboardItemCleanedError`/`isClipboardItemCleaned`/`wasClipboardItemCleaned`，`hydrateClipboardItem`/`materializeClipboardItem` 缺失记录经后端确认后转为已清理错误，`copyClipboardItem`/`copyClipboardPath`/`transformClipboardItemText`/`transformClipboardItemTextAndPaste`/`pasteClipboardItem`/`pasteToPreviousApp` 以及 `bulk.svelte.ts`、`+page.svelte::openDetail` 统一显示 `toast.itemCleaned` 而非通用失败提示；三语 i18n（`toast.itemCleaned`）与 `types.ts` 同步。references、`docs/USER_GUIDE.md`、`docs/DEFAULTS_AND_PRIVACY.md` 已更新。测试：Rust `item_operations` 12、`commands::cleanup` 14（1 项子进程夹具忽略）、`commands::files` 38、`commands::clipboard` 73、`storage::repository` 103、`lib_tests::storage_cleanup_tests` 14、`cli::api` 30 通过；前端 `clipboard-cleaned`/`clipboard`/`clipboard-usage`/`clipboard-paste`/`clipboard-transform`、controllers、main-detail/edit/save/search-latency/settings/listeners、i18n 共 14 文件 165 项与 `ipc-contract` 1 项通过；`npm run check` 0 错误（1 项既有警告）、`npm run format:check` 通过；Clippy 在既有 `collapsible_if`/`manual_pattern_char_comparison` 基线例外下无新增告警。限制：未做真实主窗/浮窗显示与隐藏的原生运行验收；可见性探测依赖主线程调度，主线程阻塞超过 1 秒时按可见延后处理。
- [x] 22. 备份范围补全（OCR 文本 + 标签色板 + 自动标签规则 + 保存搜索，不含凭据/敏感规则/CSS；恢复后补排 OCR）。证据：新增 `src-tauri/src/export/backup/metadata.rs` 定义 `{"clipboardBackupRecord":"settings"|"ocr","data":...}` 元数据记录与严格校验（`deny_unknown_fields`，范围仅已完成 OCR、有效记录在用标签色板、自动标签规则、保存搜索；凭据/隐私规则/CSS 等未知字段直接拒绝）；ZIP 无元数据保持 manifest v1，有元数据升级 v2 并新增 `metadata.jsonl`，v1 带元数据文件或 v2 缺文件均拒绝；CLIPENC2 帧语法不变，在全部条目记录后追加元数据行并计入 `Final.record_count`/`record_bytes`，条目出现在元数据之后拒绝，旧备份兼容；`records.jsonl` 与 `metadata.jsonl` 共享 512 MiB 记录预算但不计入预览资源计数/字节。仓储新增 `list_completed_ocr_for_active_images`、`list_active_tag_colors`；`Database::restore_backup_transactional_with_progress` 在单事务内应用条目、已完成 OCR（按图片内容哈希挂到本地有效图片，仅本地无 OCR 时插入）与标签色板（仅补空/缺失，本地非空颜色优先），`RestoreOutcome` 返回 `preferences` 与恢复计数。`ConfigStore::merge_restored_preferences` 与 `config/saved_searches.rs`（镜像前端归一化/边界）本地优先合并自动标签规则与保存搜索并持久化；`commands/export.rs::restore_resource_backup` 应用合并结果、更新 `CaptureState` 编译规则并在变化时广播 `general-settings-changed`，`enqueue_missing_ocr_after_restore` 仅在 OCR 引擎可用时补排恢复图片，按导入/OCR/标签色板计数清搜索缓存并广播历史/标签失效。三语 i18n `backup.description`、`docs/ENCRYPTED_BACKUP_DESIGN.md`、`docs/USER_GUIDE.md` 与 references 已同步。验证：`cargo test --lib export::backup::` 34 项通过（1 项基准忽略；含 ZIP/加密元数据往返、本地优先合并、v1 兼容与版本/格式/顺序/重复/计数拒绝）、`config::tests::restored_preferences_merge_local_first_and_keep_bounds` 与 `config::saved_searches::tests` 2 项、`commands::export::tests` 12 项通过；`cargo check --workspace --all-targets` 通过。限制：未做原生窗口恢复验收。
- [x] 23. 定时本地加密导出真正执行（轮转、上次/下次显示、默认关闭）。证据：`config/types.rs` 新增 `AutoBackupConfig`（默认关闭，`intervalHours` 仅 1/6/12/24/72/168 否则归一为 24，`keepCount` 夹取 1–20，`directory` 去空白，`enabled` 时要求目录与口令，绝对路径/非目录/口令 ≤1024 字节校验；`next_run_ms` 以 `lastRunMs` 否则 `enabledAtMs` 加间隔，启用但无锚点立即到期），`ExportConfig` 保留旧 `scheduleAutoExport` 于 flattened extras 且不迁移/不自动启用；`platform/secret_store.rs` 新增 `AutoBackupPassword`（`export.autoBackup.password`）；`config/store.rs` 抽出共享 `protect_stored_secret` 供同步与定时备份复用，新增 `auto_backup_settings`（worker 轮询不访问系统凭据库）、`auto_backup_config`、`set_auto_backup_config`（保留 worker 维护的上次状态、启用时设锚点、停用时清锚点、失败回滚并丢弃预备凭据）与 `record_auto_backup_result`。新增 `export/backup/schedule.rs` 实现本地时间 `clipboard-auto-YYYYMMDD-HHMMSS[-N].clipbackup` 命名与仅轮转匹配定时文件的保留逻辑；`commands/export/auto_backup.rs` 实现 30 秒轮询的 `AutoBackupWorker`（共享 Backup 后台操作槽、忙碌跳过不消耗计划、失败后重试节流、正常关机取消不记失败）、共享 `perform_auto_backup`（校验后创建目录、经既有 `create_backup_with_progress` 写入 CLIPENC2 密文并轮转）及 `run_auto_backup_now` 命令，`lib.rs` 注册 worker 与命令、`shutdown.rs` 停机；`commands/config/{mod,settings}.rs` 新增 `get_export_config`/`set_export_config`（返回不含口令的 `AutoBackupConfigInfo`，空白口令保留已存值，保存后广播 `export-config-changed`）；`diagnostics.rs` 导出摘要新增启用/间隔/保留数/目录与口令是否配置/上次状态白名单且不含路径、错误或口令。前端 `services/storage.ts` 新增类型与 `getExportConfig`/`setExportConfig`/`runAutoBackupNow`；新增 `AutoBackupPanel.svelte`（加载门禁与失败重试、启用/间隔/保留数/目录选择/只写口令自动保存 FIFO、启用前本地校验、失败映射与回滚、上次/下次显示、立即备份先保存再执行并刷新状态、`export-config-changed` 仅刷新状态不覆盖草稿、卸载清理监听与口令），在 `TransferPanel.svelte` 渲染并加入 `settings-search.ts`（`storage.auto-backup`）；三语 i18n 与 `types.ts`、`docs/USER_GUIDE.md`、`docs/ENCRYPTED_BACKUP_DESIGN.md`、`docs/DEFAULTS_AND_PRIVACY.md` 与 references 已同步。验证：Rust 聚焦 `export::backup::schedule` 3 项、`commands::export::auto_backup` 4 项、`scheduled_backup` 3 项、`diagnostics::tests` 6 项、`platform::secret_store::tests` 3 项、`sync_secret_updates_preserve_profiles_and_failed_save_values` 1 项通过；`cargo check --workspace --all-targets` 与工作区 Clippy `-D warnings` 无诊断；前端 `AutoBackupPanel.test.ts` 9 项及 `StorageToolsPanel.lifecycle`、`TransferPanel`、`BackupPanel`、`BackupPanel.lifecycle`、`locales`、`settings-search`、`ipc-contract` 共 8 文件 53 项通过；`npm run check` 541 文件 0 错误（1 项既有 `DetailPanel.probe.svelte` 警告）、`npm run format:prettier:check` 通过。限制：未在原生 Tauri 窗口运行真实定时调度/凭据库/界面视觉验收；相关行为由受控时间与临时目录单元测试、mock 凭据库及 jsdom 组件测试覆盖。
- [x] 24. S3 同步隐私与状态（明文上传显式确认、失败/完成事件推送面板、跳过资源可见）。证据：`SyncConfig` 新增 `allow_plaintext_upload`（默认 `false`）与 `last_sync_skipped_resources`（默认 0），`SyncConfig::requires_plaintext_confirmation()` 在无密码且未显式确认时为真；`run_sync_cancellable` 在隐私注册后、引擎启动前以 `PLAINTEXT_UPLOAD_CONFIRMATION_REQUIRED` 拒绝明文上传，`commands/sync/auto.rs` 通过 `ConfigStore::sync_run_needs_plaintext_confirmation()` 跳过到期自动运行且不推进 `last_sync_ms`、不发送失败事件，命名空间轮换按新密码是否为空写入该开关（空密码即显式明文确认，设置密码后清除）。`SyncRunResult` 新增 `skippedResources`/`pendingEntries`，每次手动/自动运行结束（含失败/取消）持久化状态与跳过资源数并广播 `sync-run-finished`（`{status, source, timestampMs, ...camelCase counters, error}`，`error` 仅诊断信息）；前端新增 `src/lib/services/sync-run.ts::parseSyncRunFinished` 校验负载，`SyncPanel.svelte` 在首次加载配置前注册监听、销毁时注销并忽略迟到事件，自动运行事件更新状态/待处理/跳过计数并提示成功/部分失败/失败/取消，手动运行事件仅刷新字段避免与 `handleSyncNow` 重复提示；无密码且未确认时显示“允许未加密上传”开关与警告说明并禁用立即同步，后端明文拒绝错误映射同一本地化提示；上次跳过资源数显示在立即同步卡片并附高级设置图片/文件上限说明。三语 i18n、`settings-search.ts`（`sync.plaintext-confirm`）、`diagnostics.rs` 摘要、`settings-shared.css` 共享 `.settings-warning-note` 及 references/文档已同步。验证：Rust `commands::sync::tests` 23 项、`config::tests` 80 项、`diagnostics::tests` 6 项通过；前端 `SyncPanel.test.ts`、`SyncPanel.lifecycle.test.ts`、`sync-run.test.ts`、`settings-search.test.ts`、`locales.test.ts` 5 文件 45 项通过；`npm run check` 0 错误（1 项既有 `DetailPanel.probe.svelte` 警告）、`rustfmt --check` 通过；未做真实 S3 桶的原生运行验收。
- [x] 25. 敏感扫描精准化（Luhn 卡号、常见 key 前缀、JWT，命中给原因；不做高熵检测）。证据：`src-tauri/src/privacy/mod.rs` 内置结构化扫描器（`SensitiveContentKind` 含 `cardNumber`/`apiKey`/`jwt`/`privateKey`/`credential`/`ssn`/`customPattern`）按边界检测 OpenAI/Anthropic `sk-`、Stripe、GitHub、GitLab、AWS、Google、Slack 常见密钥前缀与 JWT，并以 13–19 位、首位 3–6、单个空格/连字符分隔、Luhn 校验识别卡号，不做高熵检测；可编辑默认正则缩为 6 条（SSN、password/secret/api-key/token 赋值、扩展 PEM 私钥头含 PGP BLOCK），旧版两组完整默认列表在加载时迁移，自定义/部分/重排列表保持不动。`state.rs` 的 `CaptureSkipReason`/`ManualTextRejection` 携带命中类型，`commands/capture/notice.rs` 的 `capture-notice` 负载增加可选 `sensitiveKind`（按负载去重），主窗口提示条按类型显示本地化原因且不含原文；CLI/Local API 拒绝信息附带类型。测试：`privacy::tests`（含 Luhn 正反例、密钥前缀/JWT 边界与各规则命中原因）、`state::tests`、`commands::capture::notice::tests`、`config::tests` 历史默认迁移与自定义列表保留通过；前端 `capture-notice.test.ts`、`CaptureNotice.test.ts`、`main-capture-notice.test.ts`、`locales.test.ts` 与 `npm run check` 通过；仅 Windows 本地单元/组件测试，未做原生窗口视觉验收。
- [x] 26. 浮窗位置/尺寸跨关闭/重启持久化 + 最近显示器夹取。证据：`WindowConfig` 新增 `float_panel_bounds`（`conf.json` `window.floatPanelBounds`），`ConfigStore::float_panel_bounds`/`set_float_panel_bounds` 经 `mutate_and_save` 持久化并注册 `save_float_panel_bounds`；浮窗页在顶部拖动结束、缩放防抖（250 ms）、隐藏与关闭时通过 `invoke("save_float_panel_bounds")` 保存外框，`commands/float.rs` 在 `toggle_float_panel` 隐藏与空闲回收销毁前捕获外框。`position_float_panel` 依次恢复进程内槽位、持久化 bounds 或首次配置角落，`geometry::clamp_window_bounds_to_work_areas` 按最大重叠/最近显示器选择工作区、先夹取尺寸（浮窗最小 260×320，含窗口 inset）再夹取位置。测试：`geometry::tests` 6 项、`commands::float::tests` 5 项与 `config::tests::persists_float_panel_bounds` 等 13 项通过；`src/routes/float/float-page.test.ts` 32 项通过（拖动/隐藏/关闭前保存）且 `npm run check` 通过；未做真实多显示器断连/重启的原生验收。
- [x] 27. 编辑纯文本保存时保留 HTML/RTF。证据：`TextItemUpdate` 新增可选 `html_content`/`rtf_content`（`None` 经 `COALESCE` 保留原值，`Some` 在同一 UPDATE 替换并受 `MAX_IMPORT_TEXT_BYTES` 校验）；`editor.rs::edited_rich_content` 在正文未变时保留原始富文本，正文变化时仅对已有格式重建简单 HTML（转义 `&<>`、换行 `<br>`）与 RTF（`\rtf1\ansi\uc1`、转义 `\{}`、`\par`/`\tab`、UTF-16 `\uN?`）。`commands::clipboard::operations::editor::tests`（5 项）、`storage::repository::tests::lifecycle` 保留/替换/超限回滚用例及存储、剪贴板操作、outbox、orphan 相关 183 项测试通过。
- [x] 28. 图片卡片「复制图中文字」动作与识别中/失败提示。证据：`CARD_ACTION_IDS` 新增 `copyOcrText`；图片卡片悬停操作栏（`CardActions.svelte`，`scan` 图标，位于复制路径与另存为之间）与右键菜单均经 `runCardAction("copyOcrText")` 调用现有 `get_clipboard_item_ocr`：`completed` 且 `fullText` 非空时用 `writeClipboardText` 复制并提示 `toast.copySuccess`；`pending`/`processing` 提示 `card.ocrRecognizing`；`failed` 通过共享 `utils/content/ocr-failure.ts`（`ocrFailureKey`/`ocrFailureReason`）映射本地化原因（无文字为 info，其余 error）；无记录/空文本分别提示 `card.ocrNoResult`/`detail.ocrReasonNoText`；读取/写入失败提示 `detail.ocrReadFailed`/`toast.copyFailed`；非桌面运行时不调用后端并提示 `card.ocrNoResult`；非图片类型不显示该动作。`DetailOcrTab.svelte` 改用同一失败映射与共享 `OcrItemRecord`/`OcrRecordStatus` 类型，未新增 IPC 命令。测试：新增 `ClipboardCard.ocr.test.ts`（9 项）与 `ocr-failure.test.ts`（3 项）通过，`ClipboardCard.test.ts`、`DetailOcrTab.test.ts`、`main-transform.test.ts`、`locales.test.ts` 通过；`npm run check` 对本次改动文件无错误（仅并行会话进行中的 `Toolbar.test.ts` 1 项类型错误）；未做原生窗口视觉验收。
- [x] 29. 热键注册失败全局提示 + 回滚上一可用绑定。证据：`src-tauri/src/keyboard/registration.rs` 定义共享 `HotkeyRegistrationFailure`（`{action, error, fallback?, restoredShortcuts?}`，`fallback` 为 `previous|default|disabled`）、`reconcile_registration` 与 `HotkeyRegistrationStatus`；Windows 消息循环 `message_loop.rs` 就绪握手同步返回被拒绝的按键并保持其余按键继续注册，`HotkeyManager::start_with_plan`/`apply_global_plan` 返回失败列表。运行时修改全局绑定失败时回滚并重新应用上一可用配置（`KeyboardManager::restore_config` 经 `KeyboardConfigStore::replace_config` 持久化）；回滚仍失败或启动时已保存配置不可用时，失败动作回退到内置默认绑定（非空、与当前不同且校验通过）或显式空绑定（停用）并持久化生效配置；回滚持久化失败时保留尝试配置并报告原始失败。`configure_keyboard_shortcuts`/`delete_keyboard_action`/`reset_keyboard_config` 以结构化 `registration-failed` 错误返回生效配置与失败列表，同时更新状态并发送 `hotkey-registration-failed`；新增 `get_hotkey_registration_failures`/`dismiss_hotkey_registration_failures` 命令与 `hotkey-registration-cleared` 事件，成功的全局快捷键重建清除提示，窗口快捷键保存不影响提示。前端新增 `services/hotkey-notice.ts`、`components/common/HotkeyNotice.svelte`，主窗口（`+page.svelte` 顶部提示条与 `CaptureNotice` 同栈）和 `KeyboardSettingsPanel` 订阅事件、挂载时拉取状态（启动失败在监听器挂载前发出）、采用 `registration-failed` 中的生效配置并持续显示本地化失败原因，可打开快捷键设置或关闭提示；三语 i18n 与 `types.ts` 已同步。测试：`keyboard::registration` 10 项、`keyboard::` 51 项、`platform::windows::hotkey::tests` 18 项（含真实 Win32 拒绝占用键并保留其余按键）、`commands::config::misc::tests::keyboard` 3 项通过；前端 `hotkey-notice.test.ts`、`HotkeyNotice.test.ts`、`KeyboardSettingsPanel.test.ts`、`main-hotkey-notice.test.ts`、`main-capture-notice.test.ts`、`main-keyboard-sync.test.ts` 6 文件 40 项与 `locales.test.ts`/`ipc-contract.test.mjs` 9 项通过；`npm run check` 0 错误（1 项既有警告）、`npm run format:check` 通过；Clippy 在既有 `collapsible_if`/`manual_pattern_char_comparison` 基线例外下无新增告警。限制：同步回滚/启动回退仅在 Windows 生效，非 Windows 仍为异步失败上报（更新状态并发送事件，不回滚）；未做原生窗口视觉与真实占用快捷键的端到端验收。
- [x] 30. 坏库/启动恢复过程可见（原因、恢复来源、旧库位置、打开隔离目录）。证据：`src-tauri/src/storage/recovery.rs::DatabaseRecoveryReport` 新增私有 `current_database_missing`/`previous_backup_generation` 与访问器，区分缺失与损坏及是否回退到 `.backup.prev`。新增 `src-tauri/src/commands/startup.rs`：`StartupStatusState` 管理 `ok`/`recovered`/`schema-reset`/`failed` 安全状态（原因 `database-corrupt`/`database-missing`/`schema-reset`、备份新旧 `latest`/`previous`、失败原因 `recovery-unavailable`/`recovery-failed`/`unsupported-schema`/`migration-failed`/`integrity-check-failed`/`database-open-failed`/`storage-preparation-failed`/`unknown`，仅 camelCase 稳定码与后端自有路径，原始 SQLite/IO 错误只写日志），`initialize_database` 承接恢复、打开、schema 重置清理、搜索索引隔离、完整性检查、备份刷新与 OCR 重排；仅已有数据库或恢复备份触发 `schema-reset` 提示，全新库不误报；存储路径准备失败时 `configure_unavailable_storage` 只暴露日志目录。新增命令 `get_startup_status`、`dismiss_startup_recovery_notice`、`open_startup_directory`（仅接受 `data`/`quarantine`/`logs`，按后端状态解析目录，不接受前端任意路径）。`src-tauri/src/lib.rs` 抽出 `build_main_window`，存储路径准备或数据库启动失败时管理已加载配置并创建主窗口后返回 `Ok(())`，不再静默退出。前端新增 `src/lib/services/startup-status.ts`、`src/lib/components/startup/StartupRecoveryNotice.svelte`（原因、恢复来源与备份新旧、隔离旧库/旧搜索索引位置、数据影响、打开数据/隔离目录、关闭与目录失败提示）与 `StartupFailurePage.svelte`（失败原因、数据库/数据/日志路径、打开目录、退出与重试及本地化失败反馈）；`+layout.ts` 在 `load()` 等待启动状态，`+layout.svelte` 在失败时以错误页替代主界面，恢复/重置提示仅主窗口显示且关闭后隐藏；三语 i18n 与 `types.ts` 同步，references 与 `docs/USER_GUIDE.md` 已更新。验证：`cargo test --lib commands::startup` 9 项（全新库、损坏/缺失恢复、上一代备份、不可恢复失败、旧 schema 重置、不支持 schema、目录/关闭、无路径失败状态）与 `storage::recovery` 聚焦测试通过；前端 `startup-status.test.ts`、`StartupRecoveryNotice.test.ts`、`StartupFailurePage.test.ts`、`startup-layout.test.ts`、`theme-layout.test.ts`、`layout-load.test.ts`、`locales.test.ts` 共 7 文件 34 项通过；`npm run check` 538 文件 0 错误（1 项既有 `DetailPanel.probe.svelte` 警告）；本次改动文件 Prettier/rustfmt 通过；Clippy 在既有 `collapsible_if`/`manual_pattern_char_comparison` 基线例外下对本模块无新增告警（工作区全量 clippy 暂被并行会话未提交的 `export/backup/encrypted.rs` `redundant_closure` 阻塞）。限制：未做原生窗口视觉/真实损坏库启动运行验收；打开目录依赖系统 opener，失败时只显示本地化提示。
- [x] 31. 托盘菜单与快速操作标签三语化。证据：`src-tauri/src/platform/ui/tray.rs` 新增 `TrayLocale`/`TrayStrings`，托盘菜单项、暂停状态（含定时截止时间）、定时暂停子菜单、最近复制空态、重启/退出及暂停持久化原生警告均按 `general.language` 输出 English / 简体中文 / 繁體中文，`system` 复用与前端 `localeFromName` 相同的 OS locale 规则（zh-Hant/TW/HK/MO→zh-TW，其他 zh→zh-CN，其余→en）；托盘监听 `general-settings-changed` 即时重建菜单。`src-tauri/src/content/actions.rs` 的 `QuickAction` 增加 camelCase `labelKind`/`displayValue`，前端 `src/lib/utils/content/quick-action-label.ts` 按 `actions.quickAction*` i18n 键渲染三语标签，`CardActions.svelte` 使用 `$messages` 响应语言切换，日期弹窗标签在打开时本地化，`patterns.ts` 兜底检测同步提供字段并保留旧数据启发式分类；URL 标签保持后端 40 字符截断，电话保留原始格式。测试：`cargo test --lib content::actions` 15 项、`platform::ui::tray` 12 项通过（含三语字符串/警告、locale 映射及 camelCase 序列化）；`npm test -- patterns.test.ts quick-action-label.test.ts CardActions.test.ts locales.test.ts ClipboardCard.test.ts` 5 文件 26 项通过；`npm run check` 523 文件 0 错误（1 项既有 `DetailPanel.probe.svelte` 警告）；`npm run build` 通过；已更新 references 与用户文档。原生托盘菜单实际显示仍依赖桌面运行验证。
- [x] 32. 快速粘贴失败原因说明（管理员窗口/UIPI、焦点校验失败；默认不显示目标应用名）。证据：新增 `src-tauri/src/commands/config/paste_error.rs::PasteDeliveryError`（serde `{kind,message}`，kebab-case 六类：`elevated-target`/`focus-lost`/`modifier-held`/`accessibility-permission`/`unsupported`/`failed`，`from_message` 保留对旧平台字符串的分类），`paste_to_previous_application` 返回 `Result<bool, PasteDeliveryError>`；Windows `platform/windows/hotkey/paste_target.rs::target_is_elevated` 仅在失败路径以 `OpenProcess` + `OpenProcessToken`/`GetTokenInformation(TokenElevation)` 比较目标与当前进程，`send_ctrl_v` 将 `SendInput` 的 Windows error 5 映射为 UIPI/管理员窗口说明，`commands/config/misc.rs::classify_paste_failure` 将提权目标的焦点/投递失败归为 `elevated-target`。前端 `src/lib/services/clipboard.ts::pasteFailureToastKey` 按 kind 映射 `toast.pasteElevatedTargetCopied`/`toast.pasteFocusLostCopied`/`toast.pasteModifierHeldCopied` 并保留 accessibility/unsupported 与旧字符串兜底，toast 只显示本地化原因，不显示后端诊断 message 或目标应用名；三语 i18n（`en`/`zh-CN`/`zh-TW`）与 `types.ts` 同步。references（`services.md`、`hotkey-architecture.md`、`data-contracts.md`）与 `docs/USER_GUIDE.md` FAQ 已更新。测试：Rust `commands::config::paste_error` 2 项、`platform::windows::hotkey::tests` 19 项（含无效/同进程目标的提权探测）、`commands::config::` 51 项通过；前端 `clipboard-paste.test.ts` 与 `locales.test.ts` 37 项通过；`npm run check` 531 文件 0 错误（1 项既有 `DetailPanel.probe.svelte` 警告）、`npm run format:check` 通过；Clippy 在既有 `collapsible_if`/`manual_pattern_char_comparison` 基线例外下退出 0、无新增告警。限制：未做真实管理员窗口 UIPI 的原生运行验收；macOS/Linux 焦点与投递路径无真实环境，仍按分平台未验证记录。
- [x] 33. Windows OS OCR（Windows.Media.Ocr）仅作无 PP-OCR/Tesseract 时零下载兜底，并更新 `docs/OCR.md`。证据：`src-tauri/src/ocr/windows_ocr.rs` 基于 `windows` 0.62 `Windows.Media.Ocr`（仅 Windows target 依赖，零下载），按用户配置语言或 `AvailableRecognizerLanguages()` 创建引擎，`engine="windows-ocr"`、`model_version=""`；复用 `decode_image_file` 并把长边限制在 `min(MaxImageDimension(), 4000)`，转预乘 BGRA8 后 `RecognizeAsync().join()`，逐行合并词框映射回原图像素，`confidence=0.0`，空图返回成功空结果；不手工 `CoInitializeEx`/`CoUninitialize`（实测会触发 `0xc0000005`），依赖 crate 的 `CoIncrementMTAUsage`。`lib.rs` 启动顺序为 PP-OCR → 配置 Tesseract → 任意 Tesseract → `WindowsOcrEngine::new()` → Noop，运行时应用配置不静默切换；`commands/ocr.rs` 的 `usable_engine`/`has_engine` 计入 Windows OS OCR，`engine_available` 仍只反映配置引擎。测试：`ocr::windows_ocr` 6 项辅助单测、`commands::ocr::tests` 12 项、`cargo check --lib` 通过；本机 Windows 11 10.0.29712 真实样本（白底黑字 `你好 12345`，760×180）通过 `CLIPBOARD_WINDOWS_OCR_TEST_IMAGE` 门控测试输出 `language=zh-Hans-CN blocks=1 full_text="你 好 12345"`（`en-US` 本机不可用，约 43ms，块 `left=38 top=61 width=257 height=50`），仅单样本，不能证明全字体/全场景准确率；Clippy 在既有 7 项基线错误外无新增；已更新 `docs/OCR.md` 与 references。

### P2（顺手项）

- [x] 图片类文件条目生成缩略图/预览（OCR 按需，不自动跑）。证据：后端 `content/thumbnail.rs` 新增 `supports_thumbnail_mime`（仅 `image/jpeg`、`image/png`、`image/gif`、`image/webp`、`image/bmp`，按分号拆分并忽略大小写，与 `image` crate 启用的栅格格式一致）并由 `content/mod.rs` 重导出；`commands/capture/files.rs::image_file_preview_source` 只在首个存储文件的 MIME 受支持时返回预览源，`commands/capture/worker.rs` 在单文件与多文件捕获保存时把 `preview_path` 初始化为该主文件路径并排入 `ThumbnailQueue`（仅首文件，随后由 worker 写回 `previews/` 下的 JPEG 预览）；`commands/sync/mod.rs::thumbnail_source_for_item` 在同步落盘 `ClipboardKind::File` 且路径 MIME 受支持时同样排入缩略图；文件条目的自动 OCR 队列（捕获、`enqueue_missing_ocr`、不可用引擎重排）保持仅图片类型。按需 OCR：`storage/ocr_repository/impls.rs::regenerate_ocr` 接受 `kind = 'image'` 或 `kind = 'file'` 且元数据 `files[0].mimeType`/文件扩展名/`resource_path` 扩展名属于同一栅格格式集合，自动入队仍仅 `image`。前端 `src/lib/utils/content/file-preview.ts` 新增 `isImageFilePreview`/`imageFilePreviewSrc` 镜像后端格式判定与预览路径优先级（`previewPath` → `resourcePath` → `resourceMetadata.storagePath`）；`ClipboardCard.svelte` 为图片文件渲染 `.file-image-preview`（含全屏按钮、`assetUrl`）与固定高度的 `.file-title.file-image-title`，卡片高度估算 `card-height.ts` 增加 `IMAGE_FILE_TITLE_HEIGHT` 并按图片公式加文件名行计算；`CardActions.svelte`、`ClipboardCard.svelte` 右键菜单、`DetailOcrTab.svelte` 与 `DetailPanel.svelte` 仅在图片或受支持图片文件上显示/轮询 OCR，`DetailOcrTab` 的重新识别按钮触发按需 OCR；`DetailFilePreview.svelte` 对图片文件直接显示图片预览、全屏按钮与文件名/大小且不请求文本预览；`src/routes/float/+page.svelte` 为图片文件显示行缩略图与 Space 预览。测试：Rust `content::thumbnail` 6 项（含 `worker_updates_the_preview_path_for_an_image_file_record`）、`commands::capture::tests` 13 项（含 `image_file_preview_source_only_targets_supported_raster_files`）、`storage::ocr_repository` 15 项（含手工重新识别接受受支持图片文件而拒绝其他文件、自动补排仍仅图片）、`commands::sync::tests::thumbnail_source_covers_images_and_supported_image_files_only` 1 项通过；前端 `file-preview.test.ts`、`card-height.test.ts`、`ClipboardCard.image-file.test.ts`、`ClipboardCard.ocr.test.ts`、`CardActions.test.ts`、`DetailFilePreview.test.ts`、`DetailPanel.test.ts`、`DetailOcrTab.test.ts`、`float-page.test.ts` 9 文件 115 项通过；`npm run check` 543 文件 0 错误（1 项既有 `DetailPanel.probe.svelte` 警告）；`cargo fmt --check` 与工作区 Clippy `-D warnings` 通过；已同步 `.agents/skills/clipboard-dev/references/{backend-architecture,components,data-contracts}.md`、`docs/OCR.md` 与 `docs/USER_GUIDE.md`。限制：仅受支持的栅格格式生成缩略图/预览与按需 OCR，SVG/TIFF/ICO/HEIC/AVIF 保持通用/文本文件预览；历史已有文件条目不会自动回填缩略图，只有新捕获或同步落盘时生成；备份/导出中的 OCR 元数据仍只覆盖有效图片记录，不包含文件条目的 OCR；未做原生 Tauri 窗口视觉与真实捕获/同步运行验收。
- [x] 验证码识别与一键复制动作（高置信规则，不自动替换剪贴板）。证据：`src-tauri/src/content/detector.rs` 新增 `ContentMarkers.verification_codes`/`has_verification_code` 与 `extract_verification_codes`，仅在短语级关键词（verification/login/sign-in/security/confirmation/authentication/one-time code、OTP/2FA/TOTP、验证码/校验码/动态码/安全码/确认码等，不匹配裸 `code`）的前向（`验证码：123456`、`Your code is 123456`）或反向（`123456 is your Google verification code`、`123456 是您的验证码`、`Use 482913 as your security code`）语境中提取；只接受 4–8 位纯数字、`G-123456` 形式字母前缀码或 4–8 位字母数字混合码，拒绝日期、手机号、`zip/promo/error code`、否定/旧/过期语境与超长数字；`src-tauri/src/content/actions.rs` 新增 `QuickActionLabelKind::Otp`（camelCase `otp`），输出 `actionType: "copy"` 的「复制验证码」动作且仅在点击时经现有 `writeClipboardText` 路径复制，不在检测阶段改写剪贴板。前端 `src/lib/utils/content/patterns.ts` 镜像 `extractVerificationCodes` 与兜底 `detectQuickActions`（firstOnly/完整模式），`quickActionKind` 将 `otp` 独立分类，`CardActions.svelte` 使用 `lock` 图标；`quick-action-label.ts` 与 `en`/`zh-CN`/`zh-TW`/`types.ts` 新增 `actions.quickActionOtp` 三语标签（复制验证码 / 複製驗證碼 / Copy verification code）。测试：`cargo test --lib content::detector` 23 项、`content::actions` 18 项通过（含正反语境、否定/旧码/日期/裸 code 误报对照与去重）；`npx vitest run patterns.test.ts quick-action-label.test.ts CardActions.test.ts` 3 文件 21 项通过；已更新 `backend-architecture.md`、`components.md` 与 `docs/USER_GUIDE.md`。限制：仅本地单元/组件测试，未做原生窗口视觉验收；规则有意保守，未覆盖无关键词上下文的裸验证码。
- [x] 多选可见性（全选/已选数量/批量操作入口）与回收站批量恢复/彻底删除/清空。证据：`src/lib/components/common/Checkbox.svelte` 新增 `indeterminate`（effect 同步原生 input 属性，半选显示减号）；`HistoryList.svelte` 在 `hasItems` 时渲染 `.section-heading`，含全选 `Checkbox`（由 `+page.svelte` 的 `allFilteredSelected`/`someFilteredSelected` 驱动）、实时 `bulk.selectedN` 已选数量（`aria-live="polite"`）以及回收站模式下的 `.empty-recycle-btn`（busy 时禁用并显示清空中文案），选择模式下 `showCheckbox={selectedIds.size > 0}` 恢复卡片勾选框；`ClipboardCard.svelte` 将选择模式的排序徽标移到勾选框右侧（`left: 32px`）并把 `.content` 左内边距调到 `54px`，避免与勾选框重叠；`+page.svelte` 新增 `setAllFilteredSelected`、`requestEmptyRecycleBin`/`performEmptyRecycleBin`（`confirm.permanentDelete` 危险确认、`empty_recycle_bin`、清理所有已加载 deleted 行/选择/抑制 id、刷新两侧分页、成功/空/失败 toast，`Ctrl+A` 复用同一全选函数）；`BulkBar.svelte` 改用 `bulk.selectedN`；三语 i18n 同步 `bulk.selectAll`/`bulk.selectedN`（替换 `bulk.totalN`）。后端复用既有 `batch_restore_clipboard_items`/`batch_permanently_delete_clipboard_items`/`empty_recycle_bin`（未改动；`commands::clipboard::operations::tests::emptying_recycle_bin_removes_every_deleted_row_and_clears_matching_clipboard` 等既有覆盖）。测试：新增 `src/routes/main-selection-visibility.test.ts`（4 项：全选/已选数量/卡片勾选框/半选，回收站批量恢复、批量彻底删除确认与取消、标题栏清空回收站确认/取消/busy/本地清理）与 `BulkBar.test.ts` 计数断言；相关 8 个测试文件 33 项通过；`npm run check` 539 文件 0 错误（1 项既有 `DetailPanel.probe.svelte` 警告）；`npm run build` 通过；Prettier 通过。真实浏览器（Vite dev + 隔离 Chrome，`visibilityState: visible`，CDP 真实点击）在 1000×700 与 730×600、深色与浅色主题下验证：初始 8 卡片无勾选框、点击全选后 8 项选中/计数与 BulkBar 同步、取消后恢复、单卡取消后全选半选、回收站标题栏清空按钮与批量恢复/彻底删除入口、勾选框（x=16..36）与排序徽标（x=38..54）及标题起点（x=68）无重叠、无横向溢出；已更新 `references/components.md`、`docs/USER_GUIDE.md`、`README.md`、`README_EN.md`。限制：原生 Tauri 运行时的清空回收站 IPC 与真实确认对话框未手工验收（前端用 mock IPC + jsdom confirm 覆盖，浏览器预览为演示数据）。
- [x] 默认忽略应用名单补 Apple Passwords。证据：`src-tauri/src/privacy/mod.rs::PASSWORD_MANAGER_APPS` 按字母序新增 `"Apple Passwords"`，`PrivacyConfig::default` 经 `default_password_manager_apps()` 自动带入新配置忽略列表；新增 `privacy::tests::default_ignored_apps_include_apple_passwords_and_stay_sorted` 校验包含该名称且保持排序；`cargo test --lib privacy::tests` 15 项通过；`docs/DEFAULTS_AND_PRIVACY.md` 默认名单已同步（已有用户自定义忽略列表保持不动）。

## 暂不纳入实施范围

- 原生保密/瞬态格式实证（原 F08，2026-11-17 决策不做）：Windows 私有窗口站隔离实验受 `CreateWindowStationW` OS error 5 阻断、无 macOS 环境；不继续投入隔离实验与采集许可绑定。
- 默认上传全部历史、强制账号/遥测、默认无限保留。
- LLM 自动读取全部剪贴板历史、任意脚本或扩展执行引擎。
- 仅因竞品布局而重做主页面，或绕过设置 style gate。
- 为远程图片放宽全局 CSP、为外部引用开放任意路径复制、丢弃不明引用后继续清理、激进删除远端恢复数据。
- 已修复并加回归保护的命令未注册问题（`write_clipboard_html` 在 v1.8.4–v1.8.7 漏注册，113ad2d4 修复，`scripts/ipc-contract.test.mjs` 防再发）；已排除的索引漏 reload、配置回退自动上传等候选；大文件、unwrap 或缺少注释本身不构成修复任务。

## 本轮可执行清单（2026-11-17，Windows-only）

依据用户决策收敛：F08 不做；macOS/Linux 无设备保持未验证；其余在本机 Windows 收口。

1. F06：重登录刷新 `SeCreateSymbolicLinkPrivilege` 后补验符号链接/路径越界原生实测（静态防护已测）。
2. E05：结合 F06 与 V01 完成 Windows 侧另存为能力提示、粘贴降级原因的原生反馈验收。
3. V01：四格式采集/复制/粘贴保真、多窗口/焦点/快捷键/窄窗口/主题、备份恢复与 S3、安装升级（均 Windows）。
4. F07：子项已全勾且桌面已验，复核并勾选父项。
5. F09 / V03：在最终固定 HEAD 上把有界命令全量复核并入 `npm run verify` 一次完成。
6. V02：对确需更新的依赖逐项验证兼容性，不把扫描结果包装成产品漏洞。
7. 大文件复制：在隔离原生环境测量界面响应与实际粘贴时序。
8. 发版门禁：完成修复后先跑 format/check/lint + verify，格式改动单独提交，再走发布流程（本清单不触发发布）。

收尾验证记录（2026-11-08）：在 v1.8.4 / 67a1723a 的代码与锁文件树运行完整 `npm run verify`，退出码 0。Prettier、rustfmt、904 项前端测试、类型检查、前端构建、Rust 工作区测试及 Clippy 均通过；1 项前端测试跳过，类型检查保留 1 项既有测试夹具警告，Rust 忽略项仍不算完成证据。首次门禁的 IDE 元数据格式阻断通过扫描排除解决；语言扫描对 asset.localhost 的误报已精确修正。后续本次提交仅更新验证文档与 TODO，单独复查格式。

收尾验证记录（2026-12-28，最终集成验证 HEAD 75a483dc，Windows）：工作树干净，`src-tauri/Cargo.lock` 与 HEAD 一致且全部门禁命令带 `--locked`。完整 `npm run verify` 退出码 0：Prettier 与 rustfmt 通过；前端 Vitest 108 passed | 1 skipped（931 passed | 1 skipped）；`svelte-check` 486 files、0 errors、1 既有 warning（`DetailPanel.probe.svelte` 的 `state_referenced_locally`）；Vite build 成功；Rust 工作区主库 1213 passed / 18 ignored、`clipboard-sync` 87 passed / 3 ignored、`encrypted_backup_codec` 5 passed、`integration` 8 passed、`search_bench` 0 passed / 3 ignored；workspace Clippy `-D warnings` 通过。F09 有界命令用例在本次全量负载下通过；F09 子项 4 已勾选。随后提交发布脚本输出缓冲修复 16945832（`cargo metadata --locked` 输出约 3.9 MB，原 1 MB 缓冲触发 ENOBUFS；修复经 `node --check`、Prettier 与真实 metadata 命令验证）。仍保留的原生/平台缺口：F06 符号链接与路径越界原生实测（待重登录刷新 `SeCreateSymbolicLinkPrivilege`）、V01 的 Windows 四格式/多窗口/备份恢复与 S3/安装升级验收、E05 平台粘贴降级反馈与跨窗口键盘复核、大文件复制原生性能测量；macOS/Linux 无设备保持未验证。V03 父项不因自动门禁通过而勾选。

发布前门禁（2026-12-28）：在 16945832 的最终代码树上运行 `npm run format:check`、`npm run check`、`npm run lint:rust` 全部通过（svelte-check 0 errors、1 既有 warning；Clippy `-D warnings` 通过），无格式改动需要单独提交。

发布历史重写与 PR #1 合入（2026-12-29）：PR #1（fork `alanchan-io/Clipboard` 的 `feat/zh-tw-locale`，作者 Alan Chan）已通过 GitHub Rebase and merge 合入 `core`（`5d561064` 繁体中文词典、`a40585bf` Clippy 兼容修正），此前通过 cherry-pick 进入的旧提交被替换且无重复；随后将 PR 之后其余提交按原 author/committer 时间戳重放（`git rebase --committer-date-is-author-date`），丢弃旧 `v1.8.8` 与旧 `v1.9.0` 发布提交。旧的 `v1.8.8` 与 `v1.9.0` GitHub Release 与 tag 已按用户决定撤销，远端不再保留 `v1.8.8` tag/发布或同名分支，仅重新发布 `v1.9.0`；重写后的发布提交在最终树上重新生成，且仅包含 7 个发布文件。

Windows 原子替换修复（`07431978`）：重写前旧 `v1.9.0` tag CI run `52414410593` 首轮 `Rust (windows-latest)` 的 `commands::config::misc::tests::concurrent_automatic_tag_saves_follow_runtime_application_order` 报 `storage I/O error: Access is denied. (os error 5)`，`Frontend (macos-latest)` 因此被取消；根因是 Windows `storage/atomic.rs::replace_file` 的 `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` 在目标被测试线程的 `fs::metadata` 轮询句柄持有期间返回 `ERROR_ACCESS_DENIED`；修复为对 `ERROR_ACCESS_DENIED`/`ERROR_SHARING_VIOLATION`/`ERROR_LOCK_VIOLATION` 做有界退避重试（5 次，10/20/40/80/160 ms）并新增 Windows reader 持锁回归测试。修复提交 `07431978` 的 `storage::atomic` 5 项通过、该并发测试连续 30 次通过（细节见 `docs/PITFALLS.md`）；重写后的 Release run `52472978259` 成功，`v1.9.0` 于 `2026-12-29T07:43:35Z` 发布并成为 Latest，11 个资产完整，发布 body 与 tag 内 `RELEASE.md` 一致。core CI run `52472973474` 首轮仅 `Rust (macos-latest)` 因 hosted runner 排队被取消，`gh run rerun --failed` 后 attempt 2 全部 success；新 `v1.9.0` tag CI run `52472978256` 首轮 `Rust (windows-latest)` 的 `platform::windows::tests::read_clipboard_file_paths_reads_a_cf_hdrop` 偶发失败，重跑 attempt 2 全部 success。

F06 的真实临时文件测试覆盖普通路径越界、缺失源、目标覆盖、只读源、硬链接及锁定目标保护并通过；符号链接越界原生实测仍待重登录后补验（原生对话框、托管/外部/缺失源提示已于 2026-11-11 验证）。F09 根因已在 8f85f6d0 修正（夹具启动预算与生产超时分离），最终全量复核见本轮收尾记录。当前安装版 Clipboard 实例正在运行，直接原生剪贴板实验会被其采集进真实历史，本轮未强制执行；F02 原生证据已记录，F07 子项与父项已按桌面证据勾选，macOS/Linux 验收保持未完成，F08 已决策不做。V03 父项不因自动门禁通过而勾选。剩余依赖结果及 lru 的具体触发条件见 [依赖可达性复核](docs/DEPENDENCY_REACHABILITY.md)。
