# 加密可携备份设计

状态（2026-12-28）：CLIPENC2 编解码器、加密流式导出、密文 scratch 预览/恢复、格式探测与 Tauri 命令已实现并有临时数据库/文件测试；前端服务与 BackupPanel 已接入并有 jsdom 组件/生命周期测试；Windows 原生 UI、scratch 与日志检查已完成，过程见 `docs/NATIVE_VERIFICATION.md` Item 7。macOS/Linux 保持未验证记录。2027-01-02 追加语义层元数据记录（OCR 文本、标签色板、自动标签规则、保存搜索），帧语法与编解码器保持不变；同日追加默认关闭的定时本地加密导出（轮转、上次/下次显示与“立即备份”，复用同一加密写入路径，不改变 CLIPENC2 格式）。

## 保护范围

目标是保护脱离设备的备份文件：记录正文、标题、标签、来源、文件名、资源内容及原始路径。攻击者可以取得和修改备份，但没有口令。文件总大小、格式版本及分块长度会泄露；不承诺隐藏备份存在或大小。

不保护已解锁进程的内存、操作系统剪贴板、本地 SQLite/WAL、Tantivy、现有资源目录、交换文件或用户明确导出的未加密文件。S3 密码和平台密钥存储不能自动保护这些本地内容。

手动导出与恢复的口令仅由用户输入，不复用同步口令、不进入日志、操作事件或错误文本，也不持久化。UI 使用密码输入，不提供默认口令；加密导出必须确认口令，恢复使用同一用户口令。丢失口令无法恢复，没有后门或账户重置。用户仍可显式选择旧版未加密备份。

定时本地导出需要无人值守运行，其独立设置 `export.autoBackup.password` 通过 `platform/secret_store` 保护后保存在配置中（与同步凭据相同的 DPAPI/OS 凭据库封装；凭据库不可用时记录显著日志并退回明文存储，不阻断用户），密码不返回前端、不写入日志/事件/诊断包。定时设置默认关闭，不迁移或自动启用旧版 `scheduleAutoExport` 字段。

## 现有实现约束

`export/backup.rs::create_with_progress` 将 records.jsonl（以及存在元数据时的 metadata.jsonl）写入私有临时目录，再生成 ZIP；`load` 又将完整 ZIP 复制到私有临时 archive.zip。私有权限减少跨用户读取，无法等同于加密。禁止用“创建明文 ZIP，再套加密”的方式宣称没有明文临时备份。

现有约束继续保留：100,000 条记录、单条 32 MiB、记录总计 512 MiB（records.jsonl 与 metadata.jsonl 合计）、单资源 2 GiB、资源总计 16 GiB、元数据类型验证、受控资源名、预览指纹、恢复事务及维护锁。备份与恢复的可携范围仅限：有效记录与原始资源、已完成 OCR 文本、标签色板、自动标签规则、保存搜索；凭据、隐私/敏感规则、自定义 CSS、其他设置、回收站、失败/待处理 OCR 与派生预览不进入备份。恢复时条目与 OCR/标签色板在同一事务提交，本地已有标签颜色与本地 OCR 优先，偏好按本地优先合并。

## CLIPENC2 格式（已冻结）

加密格式独立于现有 ZIP v1；文件扩展名继续使用 `.clipbackup`，按固定魔数识别。未知版本直接拒绝，不能退回文本或 ZIP 猜测。格式由 `export/backup/codec.rs` 实现；任何参数或语法变更必须同时修改编解码器、单元测试与本文件。

- 头部固定 49 字节：8 字节魔数 `CLIPENC2`、1 字节版本 `2`、32 字节随机盐、8 字节随机 nonce 前缀。盐和前缀由可失败的 `SysRng` 一次填充，安全随机生成失败时中止。
- KDF：PBKDF2-HMAC-SHA256，固定 600,000 次，派生 32 字节密钥。盐为 `clipboard-portable-backup-v2\0` 拼接头部 32 字节随机盐，作为备份专属域分离。口令按 UTF-8 字节计，非空且不超过 1,024 字节。格式不接受攻击者指定的任意工作因子，也不复用依赖同步命名空间的 SessionKey。
- 加密：AES-256-GCM，16 字节认证标签。第 `index` 块（从 0 起）的 12 字节 nonce 为 `nonce_prefix || u32_be(index)`；序号不得重用或溢出。AAD 为完整 49 字节头部、`u32_be(index)` 与 `u32_be(plaintext_len)`。每块先写入 4 字节大端明文长度，再写入密文和标签。明文长度为 1 到 1,048,577（1 MiB 数据加 1 字节类型）；解析前先校验长度上限，再分配缓冲区，认证后才解释载荷。帧总数上限 4,000,000。
- 加密器在加密或写入任一失败后进入毒化状态并拒绝后续写入，防止 nonce 重用；派生密钥与载荷缓冲使用 `Zeroizing`，AES-GCM 启用 `zeroize` feature。
- 解密器在读取、认证、语法、顺序、计数或校验任一失败后进入失败状态，错误统一为 `wrong password or damaged backup`，不包含口令、解密内容或源路径。

每帧认证后的明文首字节为类型，其余为载荷：

1. `Record`：`[1] || bytes`，`bytes` 非空且最多 1 MiB；只能在资源外出现。所有 `Record` 载荷依次拼接为 JSONL 记录流，单条记录由语义层按换行解析并受 32 MiB 限制；累计最多 512 MiB。
2. `ResourceStart`：`[2] || id u32_be || declared_size u64_be || ext_len u8 || ext`。`id` 非零且在流内唯一；`declared_size` 最多 2 GiB；`ext_len` 为 1 到 16，`ext` 只允许 ASCII 字母数字。资源总数最多 1,000,000。禁止嵌套。
3. `ResourceData`：`[3] || bytes`，只能在资源内出现，`bytes` 非空且最多 1 MiB；累计不得超过 `declared_size`，全部资源累计最多 16 GiB。
4. `ResourceEnd`：`[4] || actual_bytes u64_be || sha256[32]`，固定 41 字节载荷；必须处于资源内，`actual_bytes` 必须等于累计数据字节数，`sha256` 必须等于该资源全部数据字节的 SHA-256。结束帧后回到资源外状态。
5. `Final`：`[5] || record_count u64_be || resource_count u64_be || record_bytes u64_be || resource_bytes u64_be`，固定 33 字节载荷；只能在资源外出现。`resource_count`、`record_bytes` 与 `resource_bytes` 必须等于解码器累计值；`record_count` 由语义层核对 JSONL 记录条数。必须有且只有一个 `Final`，随后必须立即 EOF；拒绝截断、尾部追加、乱序、重复、漏块及拼接。
6. 空备份仍有经过认证的 `Final` 帧（计数与字节数均为 0），不能把空文件或只有头部的文件当作成功。

语义层：全部条目记录之后可追加零条或多条元数据记录，每条为单行 JSON，以固定前缀 `{"clipboardBackupRecord":"` 开头，形如 `{"clipboardBackupRecord":"settings","data":{...}}` 或 `{"clipboardBackupRecord":"ocr","data":{...}}`。`settings` 至多一条，包含标签色板、自动标签规则与保存搜索；`ocr` 每条引用备份内一张图片条目的 ID 与内容哈希，只允许已完成且无错误的结果。元数据记录计入 `Final` 的 `record_count` 与 `record_bytes`，但不计入预览 `itemCount`、`resourceCount` 或 `resourceBytes`；条目记录不得出现在元数据记录之后。不含元数据的旧加密备份保持有效；单条元数据行同样受 32 MiB 限制，总数上限为条目上限加一。

记录与资源帧均加密；类型、内部资源 ID、扩展名与资源内容不泄露到密文外。资源只使用内部 ID，记录内的资源引用使用不含源路径的备份内部 token；不得携带可用于直接落盘的绝对或相对源路径。

## 直接流式导出

新格式直接流式导出资源与记录，不使用明文 ZIP 或 records.jsonl 临时文件。目标写入同目录密文 staging，只有完整最终帧、flush 和原子发布成功后才替换已有目的地。取消、错误、磁盘满保持已有目的地内容。加密导出不得在私有 scratch 或日志中产生明文记录/资源副本。

## 恢复和预览

输入先复制到带当前用户权限的私有密文 scratch 并计算指纹；不能在攻击者可同时改写的原文件上进行验证后恢复。任何认证错误统一反馈“口令错误或备份损坏”，不包含口令、解密内容或源路径。

预览先完整验证认证、最终帧和现有数据契约，仅读取统计，绝不写入现有数据库或资源目录。恢复重新验证同一备份指纹；口令和指纹均须匹配。改变口令、选择路径或导出模式时清空过期预览，不缓存已解密正文。

恢复不得在 OS 临时目录生成完整明文 archive/records spool。需要重复扫描时扫描密文 scratch；块内存使用后清除。最终要恢复的明文资源只能在全部认证成功后进入私有托管 staging，并继续使用现有授权、内容校验、原子发布和数据库事务。这段资源发布 staging 是本地明文存储边界的一部分，需要在 UI 隐私说明中明确，不能宣称本地数据静态加密。

取消在 KDF 前后、分块读写、验证及数据库提交前检查。事务开始后沿用当前恢复取消/回滚契约。密文 scratch 和未发布资源在失败或取消后回收；不得为清理而删除无法确认引用的既有资源。崩溃残留纳入有所有权标识的保守启动回收，不扫描或删除任意临时目录。

## UI 与契约

复用 BackupPanel 的共享设置原语与 BackgroundOperationStatus。加密是显式导出选择；旧版 ZIP 导出保留。新增 command 参数使用可选 password，空口令不能静默产生未加密文件；旧调用不带参数时保留 v1 兼容。ZIP 输出在无元数据时保持 manifest v1，携带元数据时升级为 manifest v2 并新增 `metadata.jsonl`；v1 带元数据文件或 v2 缺元数据文件均视为不一致并拒绝。

预览/恢复按文件魔数决定是否需要口令，不能凭扩展名判断。不得记录敏感 invoke 参数；检查前端及后端错误日志路径。手动 BackupPanel 的口令值在操作结束、取消或面板卸载时清除，恢复确认保留既有预览门禁；该面板的密码输入不读取后台配置。定时导出由独立的 `AutoBackupPanel`（`storage.auto-backup`）管理，经 `get_export_config` 读取不含口令的设置快照，`set_export_config` 写入（空白口令保留已存值），`run_auto_backup_now` 立即执行并复用 Backup 后台操作槽；`AutoBackupWorker` 每 30 秒检查是否到期，以 `lastRunMs`（否则 `enabledAtMs`）加间隔作为下次运行时间，启用但无锚点时立即到期。每次运行写入 `clipboard-auto-YYYYMMDD-HHMMSS[-N].clipbackup`（本地时间，冲突追加 `-2`、`-3`…），成功后只轮转同命名规则的旧定时备份，保留最新 `keepCount` 个，不删除目录中的其他备份；失败与成功都记录上次状态，正常关机的取消不记为失败以便下次启动重试。定时设置默认关闭；诊断包仅包含启用状态、间隔、保留数量及目录/口令/状态是否配置的布尔与白名单枚举，不含目录路径、上次文件路径或错误详情。

英语提示语义：Encrypted backup protects this backup file only. Local history remains unencrypted. A lost password cannot be recovered. Restore errors must say Wrong password or damaged backup without exposing content.

## 实施与验收顺序

1. 独立有界分块编解码器：认证头部/顺序/长度/终止，密钥清除与取消测试。（已完成：`export/backup/codec.rs` 单元测试覆盖头部与随机化、空流、块边界、记录/资源帧、错误口令、篡改、截断、追加、乱序、重复、漏结束/最终帧、非法类型/ID/计数、超量长度、编码器限制与写入失败毒化。）
2. 直接流式打包和密文 scratch 恢复：复用现有 metadata 与资源授权契约，禁止新增明文 archive/records spool。（已完成：`export/backup/encrypted.rs` 与 `export::backup` 分发、`inspect_resource_backup` 及可选口令命令；临时数据库/文件测试覆盖正确/错误口令、篡改、截断、追加、空备份、块边界、语义计数/引用校验、取消、目的地保护与失败回滚。启动时按所有权标记回收过期 scratch。）
3. IPC、服务、双语密码/确认流程：预览指纹和操作生命周期保持一致。（已完成：`storage.ts` 的 `inspectResourceBackup` 与可选 password 参数、BackupPanel 格式选择/创建密码确认/加密文件校验/错误口令本地化/改口令清空预览/结束与卸载清理；`BackupPanel.test.ts` 与 `BackupPanel.lifecycle.test.ts` 覆盖创建校验、旧版 ZIP、加密校验与恢复、错误口令、改口令清空预览及销毁后延迟结果。）
4. 真实临时数据库/文件测试：旧 ZIP 兼容、正确/错误口令、逐字段篡改、截断、追加、空备份、块边界、过量长度、取消、目的地保护和已有数据保护。（后端临时数据库/文件测试与前端 jsdom 组件/生命周期测试已完成，覆盖旧 ZIP 兼容与元数据记录往返/顺序/计数/校验拒绝；Windows 原生交互测试见步骤 5。）
5. Windows 原生恢复和 UI 检查；macOS/Linux 仅在匹配环境验收。检查 scratch 及日志中不存在合成秘密正文。（已完成：2026-12-28 在 Windows 11 Pro 用隔离 profile 与嵌入式 debug 构建验证加密备份创建、错误/正确口令校验、改口令清空预览、空 profile 恢复与数据库/资源/metadata 重映射；密文、scratch 与日志无合成秘密正文；详见 `docs/NATIVE_VERIFICATION.md` Item 7。macOS/Linux 未验证。）

以上验收已完成；参数或备份格式变更必须同时更新本文件和固定格式测试。
