//! Test-only scratch directory helper.

use std::path::PathBuf;

/// A writable scratch directory under the workspace's `target/`, unique per test process.
#[cfg(test)]
pub fn scratch(tag: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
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
