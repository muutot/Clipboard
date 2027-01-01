# OCR 架构

## 产品目标

复制或截取图片后，应用在后台识别图片中的文字。用户搜索识别出的任意关键词时，应直接找到对应图片。

OCR 全程默认在本地执行，不上传图片或识别结果。

## 处理管线

```text
剪贴板图片
  → 计算内容哈希并去重
  → 保存原图与缩略图
  → SQLite 写入图片记录（立即显示）
  → 后台 OCR 任务队列
  → 保存识别文字、文字块和模型版本
  → 更新 Tantivy 搜索索引
  → 搜索命中文字时返回原图片
```

剪贴板监听、缩略图生成、OCR 和搜索索引更新必须运行在独立任务中，不能阻塞界面线程。

## OCR 引擎选择

采用可替换的 `OcrEngine` 接口，业务层不直接依赖某个模型。当前实现：

- **PP-OCRv6（`ppocr`）**：主引擎，oar-ocr + ONNX Runtime，使用本地已安装的 tiny / small / medium 模型文件。
- **Tesseract（`tesseract`）**：显式可选的兼容引擎，调用系统 CLI，仅输出纯文本（无几何块）。
- **Windows OS OCR（`windows-ocr`）**：Windows 专属的零下载兜底，通过 `Windows.Media.Ocr` 使用系统已安装的识别语言包；不下载模型，设置页也没有选择项，只在没有可用 PP-OCR 模型和 Tesseract 时由启动流程启用。
- **Noop（`none`）**：所有真实引擎都不可用时的占位实现。

启动选择顺序（`src-tauri/src/lib.rs`）：

1. 已配置 `ppocr` 且所选模型文件已安装 → PP-OCR；
2. 已配置 `tesseract` 且 Tesseract 可用 → Tesseract；
3. 任意 Tesseract 可用 → Tesseract 兜底（记录回退日志）；
4. Windows 上 `Windows.Media.Ocr` 有已安装识别语言且可激活 → `windows-ocr` 兜底（记录回退日志）；
5. 否则 → Noop（记录无引擎日志）。

运行时应用配置（`set_ocr_config` / `restart_ocr_engine` / `install_ppocr`）仍要求显式配置的真实引擎：`ppocr` 必须已安装所选模型，`tesseract` 必须可用，不会静默切换到 Windows OS OCR；该兜底只参与启动选择和 `get_ocr_status` 的可用性报告。

模型下载（`install_ppocr`）受隐私开关约束：开启"仅本地模式"时拒绝联网下载（后端返回带 `local-only mode is on` 标记的错误，前端映射为本地化提示并在模型区域显示内联提示）；下载使用带超时的 HTTP 客户端，按文件字节数和 `PpOcrModelFile.sha256` 中固定的上游摘要校验后才激活模型，再将摘要记录到 `<文件名>.sha256`。再次安装发现磁盘文件与摘要不符时重新下载。升级模型时应同步维护发布标签、大小和固定摘要。

安装持有模型目录内 `.ppocr-install.lock` 的 OS 文件锁，从首次下载前一直保留到引擎激活结束。同目录的竞争安装明确返回“正在进行中”；切换设置页并重新进入不会让后台安装相互覆盖 `.part` 文件。不同模型目录可独立安装，失败后文件句柄释放，允许重试。锁文件保留，不能在释放时删除。

固定模型字节数同时是下载写盘上限。声明长度超过规格时，在创建 `.part` 前拒绝；分块响应或未声明长度的响应逐块检查剩余预算，超限块不写入并关闭、清理临时文件，不等待响应结束。进度总量使用固定规格。正常下载结束后仍检查精确大小及 SHA-256，完整校验后才激活。

引擎、模型及阈值的应用共用 `OcrWorkerManager` 的独立操作锁，串行完成读取当前设置、解析补丁、探测引擎、保存配置和重启 worker。全局配置锁在探测和 join 前释放；失败保存不重启，也不会阻塞后续重试。并发测试在旧请求保存后暂停其重启，确认新请求等待，并验证最终 worker 使用最新阈值。

### Windows OS OCR 兜底（`ocr/windows_ocr.rs`）

- **语言与可用性**：先调用 `OcrEngine::TryCreateFromUserProfileLanguages()`（用户语言配置），失败时遍历
  `AvailableRecognizerLanguages()` 逐个 `TryCreateFromLanguage`；没有任何可用识别语言时
  `is_available()` 返回 `false`，启动继续落到 Noop。语言标签来自 `RecognizerLanguage().LanguageTag()`
  （本机实测为 `zh-Hans-CN`），写入结果 `language`；可用语言取决于系统已装语言包（本机 `en-US` 不可用）。
- **诚实元数据**：`engine` 写 `"windows-ocr"`。Windows 不暴露模型版本概念，`model_version` 保持空字符串，
  不借用 PP-OCR/Tesseract 的版本号。
- **图像与缩放**：复用 `content::hash::decode_image_file`（同样受 `MAX_DECODE_DIMENSION = 16384`
  与 512 MiB 分配预算约束）。按 `OcrEngine::MaxImageDimension()`（本机实测 10000）与 4000px 上限的较小值
  等比缩放（与 PP-OCR 的 `MAX_OCR_SIDE` 一致，限制峰值内存），最长边不超过上限，短边至少保留 1px。
  缩放后的 RGBA 原地转换为预乘 alpha 的 BGRA8，经 `DataWriter` → `SoftwareBitmap::CreateCopyFromBuffer`
  送入 `RecognizeAsync()` 并阻塞等待（`.join()`）；首次 `is_available()` 探测约 5ms，本机识别约 43ms。
- **文本与几何**：`full_text` 为各非空 `OcrLine::Text()` 去首尾空白后按 `\n` 连接；空图返回成功的空结果
  （与 Tesseract 空输出一致，不制造失败/重试）。每行把所有 `OcrWord::BoundingRect()` 合并成一个包围盒，
  再按缩放比例映射回原图像素（左/上向下取整、右/下向上取整、夹取到画布，无效或空框丢弃），
  以一个按行的 `OcrTextBlock` 保存。坐标是原图像素，可直接用于预览高亮与区块选择。
  `Windows.Media.Ocr` 不报告置信度，块 `confidence` 固定为 `0.0`（不是低置信度判定，只是无数据）。
- **COM/WinRT 线程**：引擎是单元结构体，每次识别在调用线程现场创建 WinRT 引擎。`windows` crate
  的工厂加载在尚未初始化 COM 的线程上会回退 `CoIncrementMTAUsage` 并保持进程 MTA 存活，
  因此无需手动 `CoInitializeEx`/`CoUninitialize`；手工 MTA 初始化/反初始化会在跨 worker 线程复用缓存工厂时崩溃（本机已复现）。
- **实测边界**：在本机 Windows 11（10.0.29712）用白底黑字样本 `你好 12345`（Microsoft YaHei 48px）
  实测输出 `你 好 12345`，1 个行级区块（`left=38, top=61, width=257, height=50`，原图 760×180），
  耗时约 43ms；中文可能被分词为带空格的形式，一次样本不能证明全字体/全场景识别率。

## 数据模型

OCR 结果与图片记录保持一对一关系，建议包含：

```text
item_id
status                 pending / processing / completed / failed
engine
model_version
language
full_text
blocks_json            文字、置信度和图片坐标（ppocr 引擎输出检测框；windows-ocr 输出按行合并的词框并映射回原图像素，confidence 为 0.0；tesseract 仅输出纯文本，无几何数据，故为空数组）
image_hash
created_at
completed_at
error_message
```

搜索索引只保存搜索所需文字和记录 ID；完整文字块与坐标保存在 SQLite 中。

## 去重与重建

- 使用图片内容哈希复用已有 OCR 结果
- 模型版本变化时只重新处理旧版本结果
- OCR 失败需要保留状态并支持有限次数重试
- 搜索索引损坏时，从 SQLite 的 OCR 结果重建
- 删除图片记录时，同时清理 OCR 数据、索引文档和资源文件

重试的实际形态（`ocr/worker.rs`）：

- **自动**：单张图片最多 `MAX_RECOGNITION_ATTEMPTS`（3）次识别尝试，首次失败后按 1s → 2s → 4s 退避。
  重试队列只存在 worker 内存里，数据库行在整段重试窗口内保持 `processing`，因此界面显示「正在识别」是诚实的；
  进程崩溃时的中断由启动时 `requeue_interrupted_ocr` 把 `processing` 复位为 `pending` 覆盖。
  之所以不把失败行重新入队：`claim_next_ocr` 按 `created_at_ms` 排序，重新入队会让同一行在下一个轮询周期立刻被再次领取，
  其他待识别图片被迫等完整段退避。
- **手动**：详情面板「重新识别」调用 `regenerate_clipboard_item_ocr`，次数不受限，并同时作废同哈希的其他记录以便重算。该入口也接受受支持的栅格图片类文件条目（PNG / JPEG / GIF / WebP / BMP，按 metadata 的 `files[0].mimeType`/扩展名或 `resource_path` 扩展名校验）；文件条目不会自动入队 OCR，`enqueue_ocr`（捕获）、`enqueue_missing_ocr`（启动/切换引擎）和 `requeue_unavailable_engine_ocr` 仍只处理 `kind = 'image'`。
- **失败列表与批量重试**：设置 → OCR 的「识别失败任务」卡片通过 `list_failed_ocr` 展示失败图片标题与最后一次错误（按任务创建时间倒序，默认最多 50 条、后端上限 200 条）；单个「重试」或「全部重试」调用 `retry_failed_ocr`，在单个事务内把命中的 `failed` 行重置为 `pending` 并清空错误与完成时间，不影响 `pending` / `processing` / `completed` 行。「全部重试」使用 `ids: null`，覆盖未显示在截断列表中的失败任务。
- 预算耗尽后才把最后一次的错误信息落为 `failed`，因此失败原因始终是最后一次尝试的真实原因。

## 未配置引擎时的行为

不安装引擎也能正常使用应用其余功能，OCR 不应产生误导性的失败记录：

- `OcrEngine::is_ready()` 对真实引擎默认返回 `true`，`NoopOcrEngine` 返回 `false`；
  worker 在没有可用引擎时只等待停止信号，不领取 `pending` 行，因此旧待办不会被批量标成失败。
- 采集线程在新图片入库前检查 `OcrWorkerManager::engine_available()`；没有可用引擎时跳过
  `enqueue_ocr`，`regenerate_clipboard_item_ocr` 也直接返回 `false`。
- `get_ocr_status` 返回 `usableEngine`：已配置的 PP-OCR 模型已安装、Tesseract 可用，或 Windows 上
  Windows OS OCR 可用，与启动时的引擎回退规则一致；`hasEngine` 同样计入 Windows OS OCR 可用性。
  `engineAvailable` 仍只反映当前配置的引擎（PP-OCR 或 Tesseract），因此配置引擎不可用但存在兜底时，
  设置页如实显示配置引擎「不可用」，详情 OCR 标签页仍允许识别。详情 OCR 标签页据此显示「未安装 OCR 引擎」
  提示与「打开 OCR 设置」按钮。
- 启动时引擎可用（包括由 Windows OS OCR 兜底就绪），以及 `set_ocr_config` / `restart_ocr_engine` / `install_ppocr` 成功应用后，
  数据库会补齐缺失的图片 OCR 行（仅限未删除且带资源路径的图片），并把因引擎不可用而失败的行
  （无引擎、模型文件未安装、Tesseract 不可用等错误）重置为 `pending`，随后重启 worker 自动补识别。
- 成功应用配置后发送 `ocr-config-changed` 空载荷事件；已打开的详情 OCR 标签页会刷新引擎可用性
  和当前条目的识别结果，无需关闭重开。
- 详情页把已知的后端失败原因映射为本地化文案（无引擎、模型缺失、Tesseract 不可用、图片不可读、
  超时、未识别到文字），未知错误保留原始诊断文本；失败状态提供「重试 OCR」和「打开 OCR 设置」，
  无可用引擎时禁用重试。

## 界面状态

图片项目应能显示以下状态：

- 等待识别
- 正在识别
- 已识别，可查看或复制文字
- 识别失败，可重试

设置 → OCR 的任务状态卡片会显示失败数量；失败数大于 0 时额外显示失败任务列表，支持单条重试与全部重试。列表加载失败时可单独重试加载，不隐藏「全部重试」。

详情图片预览会按当前搜索词高亮 OCR 区块。OCR 标签页支持点选图片区域或勾选文字，
并按识别顺序复制所选区块；无几何数据的引擎继续显示纯文本和复制全部。
`OcrImageOverlay` 使用原图尺寸将坐标转换为显示区域百分比，校验并裁剪越界框。
重新识别时清除旧区块；状态从终态回到 pending 会恢复详情轮询。
未配置可用引擎时，详情 OCR 标签页显示本地化说明与「打开 OCR 设置」入口；识别失败时显示
本地化原因并提供重试与设置入口，不再把英文后端错误直接当作唯一提示。

## 引擎内存空闲释放（`ocr/ppocr.rs`）

PP-OCR 的 ONNX 会话（模型权重 + workspace，medium 档约几百 MB）建好后常驻进程。
为避免剪贴板应用在识别一批截图后长期空挂这块内存，worker 在空闲轮询时调用
`OcrEngine::release_idle_memory(空闲时长)`；PP-OCR 实现在空闲超过配置的
`ocr.idleReleaseSecs` 后丢弃会话，下一次识别自动重建（多付一次 1–2 秒预热）。

阈值在设置页「OCR 引擎空闲卸载」中选择，支持：立即（队列清空后）/ 30 秒 /
1 分钟 / 3 分钟 / 5 分钟 / 10 分钟（默认）/ 不卸载（跟随应用生命周期）。
后端把未知值归一化为 600；`0` 表示首个空闲轮询即释放，`u32::MAX` 表示永不释放。
设置保存走既有 `set_ocr_config` 重启路径，新阈值随新引擎生效。释放发生在两次
轮询之间、绝无推理并发持有引擎，因此无竞态；不持久化任何状态，OCR 行状态与
界面完全不受影响。Tesseract/Windows OCR/Noop 无常驻会话，保持 trait 默认 no-op。阈值判定
抽成纯函数 `should_release_session` 便于无权重测试。

## 初始性能目标

- 图片写入历史列表不等待 OCR 完成
- 相同图片不重复识别
- OCR 并发默认限制为一个任务，避免抢占前台资源
- 搜索索引在 OCR 完成后快速增量刷新
- 超大图片先缩放或分块，限制峰值内存占用

### 超大图片的实际处理（`ocr/ppocr.rs`）

只做了**缩放**，没有分块：

- 解码走项目自己的 `content::hash::decode_image_file`（与缩略图同一条路径），因此同样受
  `MAX_DECODE_DIMENSION = 16384` 与 `image` crate 默认 512 MiB 分配预算约束。
  此前用的是 oar-ocr 的 `load_image`，它只猜格式、不设上限。
- 解码后按最长边 `MAX_OCR_SIDE = 4000` 降采样再送入 `predict`。这个上限不是自定的 tunable，
  而是 oar-ocr 自己的 `DEFAULT_MAX_SIDE_LIMIT`：检测阶段本来就会把长边压到 4000 以内再缩到 960，
  所以 4000 以外的像素属于「解码了、分配了、然后丢掉」。16384×12288 的截图按 RGB 约 604 MB，缩到 4000 边约 34 MB。
- 检测返回的文字块坐标是在**送入图像**的坐标系里的，因此每一圈都会乘 `coordinate_scale` 映射回原图像素空间。
  否则限幅会把文字框错误地映射到更小的画布上，使图片预览高亮偏移。
