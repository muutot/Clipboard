# Clipboard Desktop v1.8.6

> 历史条目合并、上一应用投递与 OCR 空闲释放修复。
>
> Released: 2026-12-08

---

## 粘贴投递

- **上一应用投递加固** — Windows 前台恢复改为显式激活、焦点确认与安全注入；拒绝空句柄、零 PID 与 Clipboard 自身窗口，避免误贴并补齐 release 日志。 | [`c212eb3`](https://github.com/muutot/Clipboard/commit/c212eb3)
- **焦点恢复失败不再误报粘贴失败** — 内容已写入剪贴板但无法恢复原应用时，明确回退为“已复制”。 | [`c01ef703`](https://github.com/muutot/Clipboard/commit/c01ef703)

## 编辑合并

- **撞车编辑改为合并** — 编辑内容命中已有记录时合并到原条目，而不是因唯一约束失败；同时保留收藏并恢复回收站中的幸存记录。 | [`f53bf3b4`](https://github.com/muutot/Clipboard/commit/f53bf3b4) [`fbea2421`](https://github.com/muutot/Clipboard/commit/fbea2421)

## OCR

- **可配置 OCR 空闲释放阈值** — 空闲多久后释放 PP-OCR 会话改为设置项。 | [`fccc1b45`](https://github.com/muutot/Clipboard/commit/fccc1b45)
- **空闲 10 分钟释放 PP-OCR 会话** — 降低长时间驻留的 OCR 内存占用。 | [`5dce1008`](https://github.com/muutot/Clipboard/commit/5dce1008)

## 构建与整理

- **macOS arm64 链接修复** — 构建脚本在 macOS 上把 Clang 的 `libclang_rt.osx.a` 加入二进制链接参数，解决 ONNX Runtime CoreML 的 `___isPlatformVersionAtLeast` 未定义符号。 | [`873ad931`](https://github.com/muutot/Clipboard/commit/873ad931)
- **依赖升级** — npm 与 Rust 依赖更新到当前兼容版本。 | [`ef27a6e1`](https://github.com/muutot/Clipboard/commit/ef27a6e1)
- **Prettier 3.10 重排** — Svelte 组件按新版格式统一整理。 | [`29779301`](https://github.com/muutot/Clipboard/commit/29779301)
- **本地研究目录忽略** — Prettier 忽略本地 `dsh/` 研究输出。 | [`282b4a84`](https://github.com/muutot/Clipboard/commit/282b4a84)
- **依赖决策记录** — 补充 bincode 替换评估并刷新版本基线。 | [`b581819c`](https://github.com/muutot/Clipboard/commit/b581819c)

---

## 构建产物

- **MSI 安装包**: `Clipboard_1.8.6_x64_en-US.msi`
- **NSIS 安装包**: `Clipboard_1.8.6_x64-setup.exe`
