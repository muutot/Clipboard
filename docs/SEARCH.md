# 搜索架构

## 目标

剪贴板搜索需要在大量历史记录中保持低延迟，并正确处理中文、文件名、URL 和混合语言内容。

第一阶段的“模糊搜索”定义为：

- 查询可以包含一个或多个关键词
- 多个关键词采用 AND 语义，记录必须包含全部关键词
- 关键词顺序不影响结果
- 关键词不需要在原文中连续出现
- 连续、同序、距离更近的匹配获得更高分

例如存在以下记录：

```text
脸皮挺好
脸皮挺脏
```

查询 `脸 脏` 或 `脏 脸` 时，只返回 `脸皮挺脏`。

拼写纠错、编辑距离、拼音搜索属于后续增强能力，不与第一阶段的无序多关键词匹配混为一谈。

## 技术选择

采用两层数据架构：

- SQLite 是唯一真实数据源，保存剪贴板记录、元数据和资源路径
- Tantivy 是可丢弃、可重建的搜索索引，负责高性能全文检索

不把 SQLite FTS5 作为主搜索引擎，原因是默认分词器对中文单字及任意子串匹配支持有限。Tantivy 可以在 Rust 进程内运行，不需要额外搜索服务，也适合跨平台桌面应用。

## 索引策略

每条记录在 Tantivy 中只有 5 个字段（`src-tauri/src/search/schema.rs::build_schema`）：

| 字段            | 类型   | 取值                                      |
| :-------------- | :----- | :---------------------------------------- |
| `item_id`       | STRING | 剪贴板记录 ID，`STRING \| FAST \| STORED` |
| `kind`          | STRING | `text` / `link` / `image` / `file`        |
| `content`       | TEXT   | 见下方「合成规则」                        |
| `created_at_ms` | i64    | 创建时间戳，`FAST \| INDEXED \| STORED`   |
| `is_favorite`   | u64    | 收藏状态，`INDEXED \| FAST`               |

`content` 是**唯一一个可检索文本字段**，由 `storage/search_repository.rs::SearchDocument::from_row` 在写库时合成，
按此顺序用换行拼接非空片段：

```text
title → text_content → ocr_text（仅 status='completed'）→ source_app → 每个用户标签
```

即标题、纯文本正文、OCR 全文、来源应用名与标签名全部落在同一字段，共用同一套 1～3 字符 N-gram
（`cjk_ngram_1_3`，`LowerCaser` 过滤）分词器。这与早期「每类内容一个独立字段」的设计不同：拆成多字段会让单字 CJK 查询
必须跨字段 OR 匹配，破坏「单字命中任意位置」的契约，合成单字段则天然满足。

图片二进制和文件内容不进入索引。OCR 文字命中时返回对应的图片记录，而不是创建一条独立文本记录。

## 查询流程

`search/index.rs::SearchIndex::search` 的实际流程：

1. `extract_date_range` 先把相对日期短语从原文里摘出，得到本地时区的半开区间 `[start_ms, end_ms)`：中文支持 `今天/今日`、`昨天/昨日`、`本周/本週/这周/這週`、`上周/上週`、`本月/这个月/這個月`、`上月/上个月/上個月`，英文支持 `today`、`yesterday`、`this week`、`last week`、`this month`、`last month`（大小写不敏感、按 ASCII 词边界匹配）；命中短语全部摘除，最后一个命中的周期决定范围。`本周/上周` 覆盖完整周一至周日，`本月/上月` 覆盖完整自然月。前端 `src/lib/utils/search/date-query.ts::extractDateQuery` 使用同一短语表与范围契约做本地过滤和浏览器预览搜索。
2. 剩余内容按空白切分、去空、`to_lowercase`，再 `sort_unstable` + `dedup`——所以 `脸 脏` 与 `脏 脸`
   得到同一个表示与同一个缓存键。（**不做** NFKC 规范化：全仓没有 `nfkc` 调用。）
3. `required_ngrams`：长度 ≤3 的词原样保留（保住相邻性，`脸脏` 是一个二字子句而不是两个字子句），
   更长的词切成 3 字滑窗。
4. 每个 n-gram 生成一个 `TermQuery`，用 `BooleanQuery::intersection` 合并，实现无序 AND 匹配。
5. 日期范围（若有）生成一个 `RangeQuery`，与上一步的结果再次 `intersection`；纯日期查询因此可以没有
   任何内容子句。
6. `TopDocs::order_by_score()` 取 BM25 相关度前 `limit` 条——**得分完全来自 Tantivy**，没有额外的
   短语、同序或词距加权（早期设计里的这一层没有落地）。
7. 可选的 `apply_sort_rules` 按用户配置的排序规则稳定重排；所有排序键都相等时保留上一步的相关度顺序
   作为兜底（用 `sort_by` 而非 `sort_unstable_by` 正是为了不打乱分页）。

概念示例：

```text
输入：脏 脸
规范化关键词：[脏, 脸]
查询：MUST(脏) AND MUST(脸)
```

## 命中片段与高亮

`search_clipboard_items` 在分页切片后，只为当前返回页的条目读取 SQLite 字段来源并附上
`searchMatch: { field, excerpt, terms }`；排序缓存仍只保存摘要条目：

- `field` 按 `title` → `text` → `ocr` → `source` → `tag` 优先级选择命中词最多的字段。
- `ocr` 仅使用 `status = 'completed'` 的识别全文；日期类查询没有关键词时不返回片段。
- `excerpt` 取命中最多的行并截到 120 字符窗口（两侧按需补 `…`），`terms` 为解析后的查询词；
  仅靠 n-gram 命中时退回必需的 n-gram。
- 读取来源失败只记录日志并省略片段，不影响搜索返回；主页面卡片与浮窗搜索行展示字段标签并高亮关键词。

## 一致性与恢复

- 新记录先写入 SQLite，再异步写入 Tantivy
- 图片记录写入后立即可见，OCR 完成后再增量更新同一条搜索文档
- 删除和更新操作同时写入索引任务队列
- 索引保存格式带有独立版本号
- 应用异常退出后，可以从 SQLite 增量修复或完整重建索引
- 搜索索引不得成为用户数据的唯一副本

## 初始性能目标

- 10 万条文本记录下，普通查询 P95 小于 30 ms
- 输入到界面更新的整体延迟目标小于 50 ms
- 查询工作不阻塞剪贴板监听和界面线程
- 连续输入通过短防抖和查询取消避免无效工作
