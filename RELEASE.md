# Clipboard Desktop v1.9.0

> 繁体中文界面、加密可携带备份 `.clipbackup`、批量标签与文本变换、本地 API 设置面板、OCR 失败重试、Sync V2 收尾与发布工程加固。
>
> Released: 2026-12-29

---

## 国际化

- **新增繁体中文（zh-TW）语言** — 完整繁体中文词典，支持系统语言识别（zh-TW / zh-HK / zh-MO / zh-Hant）、语言设置、托盘菜单、内容映射与日期选择器。 | [`5d561064`](https://github.com/muutot/Clipboard/commit/5d561064)
- **支持繁体相对日期搜索** — 识别本週、這週、上週、這個月、上個月等繁体日期别名。 | [`b318c4d7`](https://github.com/muutot/Clipboard/commit/b318c4d7)

## 加密可携带备份

- **新增加密备份格式 `.clipbackup`** — 基于有界 CLIPENC2 认证流（AES-256-GCM 分块、固定迭代口令派生），导出密文直接写入、恢复前预览校验并在两遍恢复中重映射记录与资源路径；推理与校验期间使用受控 scratch 目录并在成功后清理。 | [`0d2120f6`](https://github.com/muutot/Clipboard/commit/0d2120f6) [`a62867f2`](https://github.com/muutot/Clipboard/commit/a62867f2)
- **备份面板接入加密流程** — BackupPanel 默认创建加密 `.clipbackup`，保留显式旧版未加密 ZIP 选项；错误口令或损坏备份显示本地化提示且不暴露恢复按钮；Windows 原生隔离环境验证已完成。 | [`e8119596`](https://github.com/muutot/Clipboard/commit/e8119596) [`60815880`](https://github.com/muutot/Clipboard/commit/60815880)

## 新功能与改进

- **批量打标签** — BulkBar 与 `Ctrl+T` 打开批量标签对话框，支持已有标签建议、原子追加与失败回滚。 | [`9ad95324`](https://github.com/muutot/Clipboard/commit/9ad95324)
- **卡片菜单暴露文本变换** — 直接从卡片操作菜单执行去空白、大小写转换、JSON 格式化、Base64/URL 编解码等文本变换。 | [`bf0d572f`](https://github.com/muutot/Clipboard/commit/bf0d572f)
- **本地 API 设置面板** — 在设置中启停环回 API、查看端点、复制并在线轮换 bearer token，持久化失败时回滚运行状态。 | [`2e7dacb5`](https://github.com/muutot/Clipboard/commit/2e7dacb5)
- **OCR 失败任务列表与重试** — OCR 设置面板列出失败图片及最近错误，支持单条或批量重试。 | [`c2946dad`](https://github.com/muutot/Clipboard/commit/c2946dad)

## 隐私、可靠性与同步

- **仅本地诊断包导出** — 新增不含剪贴板正文、凭据、token 与本地路径的白名单诊断包，仅保存到用户选择的位置，不自动上传。 | [`f80ec0b7`](https://github.com/muutot/Clipboard/commit/f80ec0b7)
- **粘贴降级原因反馈** — 单条与批量粘贴在平台能力不支持或恢复原应用失败时显示明确原因提示，并在 Keyboard 设置面板说明快速粘贴降级。 | [`30ed7b3c`](https://github.com/muutot/Clipboard/commit/30ed7b3c)
- **Windows 原子替换共享冲突重试** — 配置文件等 JSON 原子替换在并发 reader 或元数据查询短暂持有目标时按有界退避重试，避免 `MOVEFILE_WRITE_THROUGH` 的瞬时 `Access is denied` 直接失败；补充 Windows reader 持锁回归。 | [`07431978`](https://github.com/muutot/Clipboard/commit/07431978)
- **Sync V2 收尾证据与测试** — 覆盖命名空间轮换取消边界 failure-injection，并记录 WAN 中断重试与活动传输中退出的原生时序证据。 | [`0625368a`](https://github.com/muutot/Clipboard/commit/0625368a) [`5b31cb5f`](https://github.com/muutot/Clipboard/commit/5b31cb5f)

## 修复与兼容

- **注册富文本剪贴板写入命令** — `write_clipboard_html` 重新注册到 Tauri handler，恢复富文本 HTML 写入。 | [`113ad2d4`](https://github.com/muutot/Clipboard/commit/113ad2d4)
- **不支持 HTML 写入时回退浏览器剪贴板** — 仅在 Tauri 返回 unsupported 消息时回退 `navigator.clipboard.write`，桌面路径保持原样。 | [`edca29b8`](https://github.com/muutot/Clipboard/commit/edca29b8)
- **GitCode 更新检查选择最高稳定版本** — 读取发布列表并在本地按 SemVer 选择最高稳定版本，规避 `/releases/latest` 返回旧镜像的问题。 | [`75a483dc`](https://github.com/muutot/Clipboard/commit/75a483dc)
- **Rust 1.101 Clippy 兼容** — 调整同步上传路径的惰性求值写法，消除 `unnecessary_lazy_evaluations` 警告。 | [`a40585bf`](https://github.com/muutot/Clipboard/commit/a40585bf)

## 工程与文档

- **Cargo.lock 防漂移与 `--locked`** — 发布脚本只同步根包版本行并通过 `cargo metadata --locked` 校验；CI、发布、同步与本机流水线全部使用 `--locked`，并提高 `cargo metadata` 输出缓冲以避免大锁文件导致 ENOBUFS。 | [`855fcd12`](https://github.com/muutot/Clipboard/commit/855fcd12) [`16945832`](https://github.com/muutot/Clipboard/commit/16945832)
- **IPC 契约测试** — 新增前端调用命令与 Tauri handler 注册一致性的自动检查。 | [`7517022c`](https://github.com/muutot/Clipboard/commit/7517022c)
- **CI 与发布加固** — 固定 Rust 工具链、将发布/安装器脚本纳入 CI、扩展 Sync S3 路径过滤、并行化发布验证并补充 issue/PR 模板与安全策略。 | [`5cbbf638`](https://github.com/muutot/Clipboard/commit/5cbbf638) [`aa2925bc`](https://github.com/muutot/Clipboard/commit/aa2925bc) [`2392540c`](https://github.com/muutot/Clipboard/commit/2392540c) [`2e287df2`](https://github.com/muutot/Clipboard/commit/2e287df2) [`3322cdf0`](https://github.com/muutot/Clipboard/commit/3322cdf0)
- **依赖与文档治理** — 刷新依赖审计结论，归档 v1.8 历史文档并明确 `core` 与 `vX.Y.Z` 发布分支模型，记录繁体中文契约、主题矩阵、派生数据清理与最终集成验证证据。 | [`15b4013a`](https://github.com/muutot/Clipboard/commit/15b4013a) [`fa02605d`](https://github.com/muutot/Clipboard/commit/fa02605d) [`dc6e03cb`](https://github.com/muutot/Clipboard/commit/dc6e03cb) [`2c8f15ee`](https://github.com/muutot/Clipboard/commit/2c8f15ee) [`8e759120`](https://github.com/muutot/Clipboard/commit/8e759120) [`ea3a8c90`](https://github.com/muutot/Clipboard/commit/ea3a8c90) [`5072be02`](https://github.com/muutot/Clipboard/commit/5072be02)

---

## 构建产物

- **MSI 安装包**: `Clipboard_1.9.0_x64_en-US.msi`
- **NSIS 安装包**: `Clipboard_1.9.0_x64-setup.exe`
