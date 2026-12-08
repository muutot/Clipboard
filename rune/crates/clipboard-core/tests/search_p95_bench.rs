//! Local LIKE full-scan search latency baseline (F15 evidence, NOT a release-equivalence gate).
//!
//! IMPORTANT — do not compare these numbers with the released build's Tantivy index path:
//! - The release `src-tauri/src/performance/search_latency.rs` records searches served by the
//!   Tantivy index, where the F15 target is `< 0.1 ms`. A SQLite `LIKE '%term%'` predicate cannot
//!   use an index and physically scans every row, so it can never reach that figure.
//! - This test measures the Rune preview's *read-only* `HistoryReader` on an 80,000-row fixture.
//!   The meaningful yardstick here is the product's "300 ms debounce + 16 ms frame budget", not
//!   `0.1 ms`. Passing this test establishes local measurement capability only; F15 stays
//!   `unverified` and is NOT promoted to `equivalent`.
//! - Percentiles reuse the release algorithm: sort ascending, then take index
//!   `ceil(q * n) - 1` (clamped), exactly as `search_latency.rs::p95_latency` does.

use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use clipboard_core::history::HistoryReader;
use rusqlite::{Connection, params};

const ROW_COUNT: usize = 80_000;
const SAMPLES: usize = 40;
const WARMUP: usize = 2;
/// Repeat each query several times and judge on the fastest round. A single wall-clock window
/// is easily inflated by OS scheduling on a shared machine; the minimum round is the
/// uncontended latency, the same filtering the 10k frame-budget tests use. The 300 ms ceiling is
/// unchanged — we filter scheduler jitter, not weaken the contract.
const ROUNDS: usize = 3;
const LIMIT: u32 = 500;
const DAY_MS: i64 = 86_400_000;
/// F15's user-visible ceiling: the 300 ms search debounce. A p95 above this would be felt.
const P95_BUDGET_MS: f64 = 300.0;

/// Mirrors `test_support::scratch`: Cargo always creates `target/`, and the temp dir is not
/// writable in every sandbox. Integration tests cannot call the crate-private `#[cfg(test)]`
/// helper, so the same layout is reproduced here.
fn scratch(tag: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest
        .parent()
        .and_then(|parent| parent.parent())
        .expect("crate is under rune/crates");
    let directory = workspace
        .join("target")
        .join("test-tmp")
        .join(format!("{tag}-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("create scratch dir");
    directory
}

/// Build one 80k-row DB in a single transaction, following the `history` / `history_write`
/// fixture pattern (minimal schema + direct SQL, so fixture creation stays fast).
fn build_fixture() -> (PathBuf, i64) {
    let root = scratch("search-p95-bench");
    let directory = root.join("storage").join("database");
    std::fs::create_dir_all(&directory).expect("create storage dir");
    let path = directory.join("clipboard.sqlite3");

    let mut connection = Connection::open(&path).expect("open fixture db");
    connection
        .execute_batch(
            "CREATE TABLE clipboard_items (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 title TEXT NOT NULL,
                 text_content TEXT,
                 source_app TEXT,
                 size_bytes INTEGER NOT NULL,
                 created_at_ms INTEGER NOT NULL,
                 last_used_at_ms INTEGER,
                 is_favorite INTEGER NOT NULL DEFAULT 0,
                 deleted INTEGER NOT NULL DEFAULT 0,
                 metadata_json TEXT
             );
             CREATE TABLE item_tags (
                 item_id TEXT NOT NULL,
                 tag TEXT NOT NULL,
                 PRIMARY KEY (item_id, tag)
             );
             CREATE INDEX item_tags_tag_idx ON item_tags (tag, item_id);",
        )
        .expect("create fixture schema");

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_millis() as i64;
    let words = ["剪贴板", "笔记", "代码", "图片"];

    let transaction = connection.transaction().expect("begin fixture tx");
    {
        let mut item = transaction
            .prepare(
                "INSERT INTO clipboard_items
                 (id, kind, title, text_content, source_app, size_bytes,
                  created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, 'text', ?2, ?3, 'fixture', 12, ?4, ?5, 0, 0, ?6)",
            )
            .expect("prepare item insert");
        let mut tag = transaction
            .prepare("INSERT INTO item_tags (item_id, tag) VALUES (?1, 'work')")
            .expect("prepare tag insert");

        for index in 0..ROW_COUNT {
            let word = words[index % words.len()];
            let title = format!("{word} 条目 {index}");
            // Every row carries a literal '%' so the wildcard case exercises the LIKE ESCAPE
            // path; "测试" appears on one third of rows so the multi-word AND is selective.
            let text = if index % 3 == 0 {
                format!("{word} 测试记录 {index} 剪贴% 通配符")
            } else {
                format!("{word} 内容 {index} 剪贴% 通配符")
            };
            // One in 30 rows is "today" (UTC frame, offset 0 injected below); one in 10 has the
            // `work` tag; `last_used_at_ms` is unique so ORDER BY is deterministic.
            let created = now_ms - ((index % 30) as i64) * DAY_MS;
            let metadata = if index % 10 == 0 {
                "{\"tags\":[\"work\"]}"
            } else {
                "{}"
            };
            let id = format!("row-{index}");
            item.execute(params![id, title, text, created, created, metadata])
                .expect("insert fixture item");
            if index % 10 == 0 {
                tag.execute(params![format!("row-{index}")])
                    .expect("insert fixture tag");
            }
        }
    }
    transaction.commit().expect("commit fixture tx");
    drop(connection);

    (path, now_ms)
}

/// Release `search_latency.rs` percentile: sorted ascending, index `ceil(q*n)-1` clamped.
fn percentile(sorted: &[f64], q: f64) -> f64 {
    let idx = ((sorted.len() as f64) * q).ceil() as usize;
    sorted[idx.saturating_sub(1).min(sorted.len() - 1)]
}

#[test]
fn search_p95_stays_within_300ms_debounce_budget() {
    let (path, now_ms) = build_fixture();
    let reader = HistoryReader::open_file(&path).expect("open read-only reader");

    // (label, query) — five shapes that all go through the LIKE full-scan path.
    let cases: [(&str, &str); 5] = [
        ("单中文词", "剪贴板"),
        ("多词 AND", "剪贴板 测试"),
        ("tag:", "tag:work"),
        ("日期短语", "今天"),
        ("通配符", "剪贴%"),
    ];

    let mut all_samples: Vec<f64> = Vec::new();

    for (label, query) in cases {
        // Warm up like the Rune frame-budget tests: discard cold-cache outliers, keep the
        // contract (300 ms) unchanged.
        for _ in 0..WARMUP {
            reader
                .list_filtered_at_offset(Some(query), false, None, LIMIT, now_ms, 0)
                .expect("warm-up query");
        }

        let mut best_samples: Option<Vec<f64>> = None;
        let mut best_p95 = f64::INFINITY;
        for round in 0..ROUNDS {
            let mut samples = Vec::with_capacity(SAMPLES);
            for _ in 0..SAMPLES {
                let started = Instant::now();
                let rows = reader
                    .list_filtered_at_offset(Some(query), false, None, LIMIT, now_ms, 0)
                    .expect("benchmark query");
                let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                assert!(
                    !rows.is_empty(),
                    "query {query:?} should match fixture rows"
                );
                samples.push(elapsed_ms);
            }
            samples.sort_unstable_by(|a, b| a.partial_cmp(b).expect("finite durations"));
            let p95 = percentile(&samples, 0.95);
            println!(
                "[search-p95] {label:<10} query={query:?} round={round} n={SAMPLES} p95={p95:.2}ms"
            );
            if p95 < best_p95 {
                best_p95 = p95;
                best_samples = Some(samples);
            }
        }
        let samples = best_samples.expect("at least one round");
        let p50 = percentile(&samples, 0.50);
        let p95 = best_p95;
        println!(
            "[search-p95] {label:<10} query={query:?} best-of-{ROUNDS} p50={p50:.2}ms p95={p95:.2}ms"
        );
        assert!(
            p95 < P95_BUDGET_MS,
            "LIKE full-scan p95 {p95:.2}ms for {label} (best of {ROUNDS}) exceeded the 300 ms debounce budget"
        );
        all_samples.extend(samples);
    }

    all_samples.sort_unstable_by(|a, b| a.partial_cmp(b).expect("finite durations"));
    let p50 = percentile(&all_samples, 0.50);
    let p95 = percentile(&all_samples, 0.95);
    println!(
        "[search-p95] OVERALL    n={} p50={p50:.2}ms p95={p95:.2}ms budget={P95_BUDGET_MS}ms",
        all_samples.len()
    );
    assert!(
        p95 < P95_BUDGET_MS,
        "overall LIKE full-scan p95 {p95:.2}ms exceeded the 300 ms debounce budget"
    );
}
