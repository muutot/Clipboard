use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const OAR_HOME_DIR: &str = "ppocr";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PpOcrModelFile {
    pub filename: &'static str,
    pub label: &'static str,
    pub size_bytes: u64,
    /// Pinned SHA-256 of the upstream release asset (from the GitHub release
    /// digest). The downloaded bytes must match before the file is activated,
    /// so a replaced asset, TLS interception, or corruption is rejected.
    pub sha256: &'static str,
    pub url: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PpOcrModelSpec {
    pub id: &'static str,
    pub model_version: &'static str,
    pub detection: PpOcrModelFile,
    pub recognition: PpOcrModelFile,
    pub dictionary: PpOcrModelFile,
}

impl PpOcrModelSpec {
    pub fn files(&self) -> [PpOcrModelFile; 3] {
        [self.detection, self.recognition, self.dictionary]
    }
}

const TINY_MODEL: PpOcrModelSpec = PpOcrModelSpec {
    id: "tiny",
    model_version: "v6-tiny",
    detection: PpOcrModelFile {
        filename: "pp-ocrv6_tiny_det.onnx",
        label: "检测模型",
        size_bytes: 1_780_590,
        sha256: "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/pp-ocrv6_tiny_det.onnx"
        ),
    },
    recognition: PpOcrModelFile {
        filename: "pp-ocrv6_tiny_rec.onnx",
        label: "识别模型",
        size_bytes: 4_462_639,
        sha256: "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/pp-ocrv6_tiny_rec.onnx"
        ),
    },
    dictionary: PpOcrModelFile {
        filename: "ppocrv6_tiny_dict.txt",
        label: "字典文件",
        size_bytes: 27_156,
        sha256: "c5cbe34ef40c29c4df07ed012bf96569cb69a2d2a01a07027e9f13cb832bd9cd",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/ppocrv6_tiny_dict.txt"
        ),
    },
};

const SMALL_MODEL: PpOcrModelSpec = PpOcrModelSpec {
    id: "small",
    model_version: "v6-small",
    detection: PpOcrModelFile {
        filename: "pp-ocrv6_small_det.onnx",
        label: "检测模型",
        size_bytes: 9_880_512,
        sha256: "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/pp-ocrv6_small_det.onnx"
        ),
    },
    recognition: PpOcrModelFile {
        filename: "pp-ocrv6_small_rec.onnx",
        label: "识别模型",
        size_bytes: 21_159_378,
        sha256: "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/pp-ocrv6_small_rec.onnx"
        ),
    },
    dictionary: PpOcrModelFile {
        filename: "ppocrv6_dict.txt",
        label: "字典文件",
        size_bytes: 74_947,
        sha256: "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/ppocrv6_dict.txt"
        ),
    },
};

const MEDIUM_MODEL: PpOcrModelSpec = PpOcrModelSpec {
    id: "medium",
    model_version: "v6-medium",
    detection: PpOcrModelFile {
        filename: "pp-ocrv6_medium_det.onnx",
        label: "检测模型",
        size_bytes: 62_032_837,
        sha256: "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/pp-ocrv6_medium_det.onnx"
        ),
    },
    recognition: PpOcrModelFile {
        filename: "pp-ocrv6_medium_rec.onnx",
        label: "识别模型",
        size_bytes: 76_554_979,
        sha256: "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/pp-ocrv6_medium_rec.onnx"
        ),
    },
    dictionary: PpOcrModelFile {
        filename: "ppocrv6_dict.txt",
        label: "字典文件",
        size_bytes: 74_947,
        sha256: "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
        url: concat!(
            "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0",
            "/ppocrv6_dict.txt"
        ),
    },
};

pub const SUPPORTED_MODEL_SPECS: [PpOcrModelSpec; 3] = [TINY_MODEL, SMALL_MODEL, MEDIUM_MODEL];

pub fn models_dir(storage_path: &Path) -> PathBuf {
    storage_path.join("models").join(OAR_HOME_DIR)
}

pub fn set_oar_home(dir: &Path) {
    // FIXME: Audit that the environment access only happens in single-threaded code.
    unsafe { std::env::set_var("OAR_HOME", dir) };
}

pub fn model_spec(value: &str) -> Option<&'static PpOcrModelSpec> {
    match value.trim() {
        "tiny" => Some(&SUPPORTED_MODEL_SPECS[0]),
        "small" | "large" => Some(&SUPPORTED_MODEL_SPECS[1]),
        "medium" => Some(&SUPPORTED_MODEL_SPECS[2]),
        _ => None,
    }
}

pub fn default_model_spec() -> &'static PpOcrModelSpec {
    &SUPPORTED_MODEL_SPECS[1]
}

pub fn model_file_is_installed(dir: &Path, file: &PpOcrModelFile) -> bool {
    dir.join(file.filename)
        .metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == file.size_bytes)
}

/// Path of the locally recorded SHA-256 digest for an installed model file
/// (trust-on-first-use pinning: written after every successful download).
pub fn model_digest_path(dir: &Path, file: &PpOcrModelFile) -> PathBuf {
    dir.join(format!("{}.sha256", file.filename))
}

fn compute_file_sha256(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut hasher = Sha256::new();
    let mut source = std::fs::File::open(path)?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Returns whether `path` hashes to the expected lowercase hex SHA-256. Used to
/// verify a downloaded model against its pinned upstream digest before it is
/// renamed into place.
pub fn file_matches_sha256(path: &Path, expected: &str) -> std::io::Result<bool> {
    Ok(compute_file_sha256(path)?.eq_ignore_ascii_case(expected))
}

/// Hashes `path` once, returning the computed digest when it matches `expected`
/// (case-insensitively) and `None` otherwise. Lets the download path verify the
/// pinned digest and retain the exact bytes for the TOFU sidecar in one pass.
pub fn compute_and_verify_sha256(path: &Path, expected: &str) -> std::io::Result<Option<String>> {
    let digest = compute_file_sha256(path)?;
    Ok(if digest.eq_ignore_ascii_case(expected) {
        Some(digest)
    } else {
        None
    })
}

/// Hashes `path` and persists the digest next to the model file so later
/// install attempts can detect on-disk corruption or replacement. Publication
/// replaces the sidecar entry without writing through an existing link.
pub fn record_model_digest(dir: &Path, file: &PpOcrModelFile) -> std::io::Result<()> {
    let digest = compute_file_sha256(&dir.join(file.filename))?;
    record_model_digest_with_hash(dir, file, digest)
}

/// Persists an already-computed lowercase hex digest. Used by the download
/// path, which verifies the pinned digest on the temporary file immediately
/// before renaming it into place — re-hashing the renamed bytes would read the
/// whole model a second time for no new information.
pub fn record_model_digest_with_hash(
    dir: &Path,
    file: &PpOcrModelFile,
    digest: String,
) -> std::io::Result<()> {
    let sidecar = model_digest_path(dir, file);
    crate::content::file_store::store_atomically(&sidecar, |temporary| {
        std::fs::write(temporary, digest)
    })
    .map_err(|error| match error {
        crate::storage::StorageError::Io(error) => error,
        error => std::io::Error::other(error.to_string()),
    })
    .map_err(|error| error_with_path("record model digest", sidecar, error))?;
    invalidate_digest_cache(&dir.join(file.filename));
    Ok(())
}

/// Process-wide cache of digest verification results, keyed by model path and
/// invalidated by length/mtime. Diagnostics and status commands poll every few
/// seconds; without this they would re-read and SHA-256 hundreds of MB of ONNX
/// weights on every poll while the file is unchanged.
fn digest_cache() -> &'static Mutex<HashMap<PathBuf, (DigestCacheKey, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (DigestCacheKey, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DigestCacheKey {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

fn invalidate_digest_cache(path: &Path) {
    if let Ok(mut cache) = digest_cache().lock() {
        cache.remove(path);
    }
}

/// Returns `false` when a locally recorded digest exists but the model file
/// no longer matches it. Missing digests (models installed before TOFU
/// pinning was introduced) fall back to the size-only check.
pub fn model_digest_matches(dir: &Path, file: &PpOcrModelFile) -> bool {
    let model_path = dir.join(file.filename);
    let Ok(metadata) = std::fs::metadata(&model_path) else {
        return false;
    };
    let key = DigestCacheKey {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    };
    if let Ok(cache) = digest_cache().lock()
        && let Some((cached_key, matches)) = cache.get(&model_path)
        && *cached_key == key
    {
        return *matches;
    }

    let digest_path = model_digest_path(dir, file);
    let matches = match std::fs::read_to_string(&digest_path) {
        Ok(recorded) => {
            let recorded = recorded.trim();
            match compute_file_sha256(&model_path) {
                Ok(actual) => actual.eq_ignore_ascii_case(recorded),
                Err(error) => {
                    crate::log_event!(
                        "[ocr] cannot hash {} for digest verification: {error}",
                        file.filename
                    );
                    false
                }
            }
        }
        Err(_) => true,
    };
    if let Ok(mut cache) = digest_cache().lock() {
        cache.insert(model_path, (key, matches));
    }
    matches
}

fn error_with_path(context: &str, path: PathBuf, error: std::io::Error) -> std::io::Error {
    std::io::Error::new(
        error.kind(),
        format!("{context} {}: {error}", path.display()),
    )
}

/// Readiness check used at startup and by status queries: size plus the
/// trust-on-first-use digest when one was recorded. Files installed before
/// digest pinning have no `.sha256` sidecar and keep the size-only fallback
/// inside [`model_digest_matches`].
pub fn model_is_installed(dir: &Path, spec: &PpOcrModelSpec) -> bool {
    spec.files()
        .iter()
        .all(|file| model_file_is_installed(dir, file) && model_digest_matches(dir, file))
}

pub fn installed_model_variants(dir: &Path) -> Vec<&'static str> {
    SUPPORTED_MODEL_SPECS
        .iter()
        .filter(|spec| model_is_installed(dir, spec))
        .map(|spec| spec.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::time::SystemTime;

    use super::{
        PpOcrModelFile, SUPPORTED_MODEL_SPECS, compute_and_verify_sha256, file_matches_sha256,
        model_digest_matches, model_is_installed, model_spec, record_model_digest,
    };

    #[test]
    fn verify_sha256_returns_the_exact_digest_only_on_match() {
        let dir = std::env::temp_dir().join(format!("ocr-sha-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("weights.bin");
        std::fs::write(&file, b"model-bytes-1234567890").unwrap();
        let expected = super::compute_file_sha256(&file).unwrap();

        // Match: same verdict as file_matches_sha256, and the returned digest
        // is byte-identical to a fresh hash (the string written to the sidecar).
        assert!(file_matches_sha256(&file, &expected).unwrap());
        assert_eq!(
            compute_and_verify_sha256(&file, &expected)
                .unwrap()
                .as_deref(),
            Some(expected.as_str())
        );
        // Case-insensitive match still yields the canonical lowercase digest.
        assert_eq!(
            compute_and_verify_sha256(&file, &expected.to_uppercase())
                .unwrap()
                .as_deref(),
            Some(expected.as_str())
        );
        // Mismatch: None, consistent with file_matches_sha256 returning false.
        assert!(!file_matches_sha256(&file, &format!("{:064x}", 0)).unwrap());
        assert_eq!(
            compute_and_verify_sha256(&file, &format!("{:064x}", 0)).unwrap(),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_supported_model_file_has_a_pinned_sha256() {
        for spec in SUPPORTED_MODEL_SPECS {
            for file in spec.files() {
                assert_eq!(file.sha256.len(), 64, "{}", file.filename);
                assert!(
                    file.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                    "{} pinned digest is not hex",
                    file.filename
                );
            }
        }
    }

    #[test]
    fn pinned_digest_verifies_downloaded_bytes() {
        let dir = temporary_test_directory("pinned-digest");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("model.bin");
        fs::write(&path, b"hello").unwrap();
        // SHA-256("hello").
        assert!(
            file_matches_sha256(
                &path,
                "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
            )
            .unwrap()
        );
        assert!(
            !file_matches_sha256(
                &path,
                "0000000000000000000000000000000000000000000000000000000000000000"
            )
            .unwrap()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recording_digest_preserves_an_existing_sidecar_external_alias() {
        let dir = temporary_test_directory("digest-alias");
        fs::create_dir_all(&dir).unwrap();
        let file = PpOcrModelFile {
            filename: "synthetic-model.bin",
            label: "synthetic",
            size_bytes: 5,
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            url: "http://127.0.0.1/unused",
        };
        fs::write(dir.join(file.filename), b"hello").unwrap();
        let unrelated = dir.join("unrelated.txt");
        fs::write(&unrelated, b"unrelated existing content").unwrap();
        let sidecar = super::model_digest_path(&dir, &file);
        fs::hard_link(&unrelated, &sidecar).unwrap();

        let result = record_model_digest(&dir, &file);
        let original = fs::read(&unrelated).unwrap();
        let recorded = fs::read_to_string(&sidecar).unwrap();
        let matches = model_digest_matches(&dir, &file);
        let entries = fs::read_dir(&dir).unwrap().count();
        fs::remove_dir_all(dir).unwrap();

        assert!(result.is_ok());
        assert_eq!(original, b"unrelated existing content");
        assert_eq!(recorded, file.sha256);
        assert!(matches);
        assert_eq!(
            entries, 3,
            "no owned staging should remain after publication"
        );
    }

    #[test]
    fn failed_digest_publication_preserves_destination_and_allows_retry() {
        let dir = temporary_test_directory("digest-publication-error");
        fs::create_dir_all(&dir).unwrap();
        let file = model_spec("tiny").unwrap().dictionary;
        create_sized_file(&dir, &file);
        let sidecar = super::model_digest_path(&dir, &file);
        fs::create_dir(&sidecar).unwrap();
        fs::write(sidecar.join("keep"), b"existing content").unwrap();

        let result = record_model_digest(&dir, &file);
        let preserved = fs::read(sidecar.join("keep")).unwrap();
        let entries = fs::read_dir(&dir).unwrap().count();
        fs::remove_dir_all(&sidecar).unwrap();
        let retry = record_model_digest(&dir, &file);
        let matches = model_digest_matches(&dir, &file);
        fs::remove_dir_all(dir).unwrap();

        assert!(result.is_err());
        assert_eq!(preserved, b"existing content");
        assert_eq!(entries, 2, "failed writes must remove their owned staging");
        assert!(retry.is_ok());
        assert!(matches);
    }

    #[test]
    fn maps_supported_and_legacy_variant_names_to_canonical_specs() {
        assert_eq!(model_spec("tiny").unwrap().id, "tiny");
        assert_eq!(model_spec("small").unwrap().id, "small");
        assert_eq!(model_spec("medium").unwrap().id, "medium");
        assert_eq!(model_spec("large").unwrap().id, "small");
        assert!(model_spec("unknown").is_none());
    }

    #[test]
    fn detects_only_complete_files_for_the_selected_variant() {
        let dir = temporary_test_directory("variant-files");
        fs::create_dir_all(&dir).unwrap();
        let tiny = model_spec("tiny").unwrap();

        assert!(!model_is_installed(&dir, tiny));
        for file in tiny.files() {
            create_sized_file(&dir, &file);
        }
        assert!(model_is_installed(&dir, tiny));
        assert!(!model_is_installed(&dir, model_spec("small").unwrap()));

        File::options()
            .write(true)
            .open(dir.join(tiny.detection.filename))
            .unwrap()
            .set_len(tiny.detection.size_bytes - 1)
            .unwrap();
        assert!(!model_is_installed(&dir, tiny));

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn installed_check_rejects_same_size_replacement_after_pinning() {
        let dir = temporary_test_directory("installed-digest");
        fs::create_dir_all(&dir).unwrap();
        let tiny = model_spec("tiny").unwrap();
        for file in tiny.files() {
            create_sized_file(&dir, &file);
            record_model_digest(&dir, &file).unwrap();
        }
        assert!(model_is_installed(&dir, tiny));

        // Same-size content swap must fail readiness so startup re-downloads
        // instead of crashing at first predict.
        let first = tiny.files()[0];
        let path = dir.join(first.filename);
        let mut bytes = fs::read(&path).unwrap();
        bytes[0] ^= 0xff;
        fs::write(&path, &bytes).unwrap();
        assert!(!model_is_installed(&dir, tiny));

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tofu_digest_detects_post_install_modification() {
        let dir = temporary_test_directory("tofu-digest");
        fs::create_dir_all(&dir).unwrap();
        let file = model_spec("tiny").unwrap().dictionary;

        create_sized_file(&dir, &file);
        // No digest recorded yet (legacy install): size-only fallback applies.
        assert!(model_digest_matches(&dir, &file));

        record_model_digest(&dir, &file).unwrap();
        assert!(model_digest_matches(&dir, &file));
        // Second read is served from the length/mtime cache.
        assert!(model_digest_matches(&dir, &file));

        // Flip one byte in place: same size, different content. The mtime
        // changes, so the cache must invalidate and report the mismatch.
        let path = dir.join(file.filename);
        let mut bytes = fs::read(&path).unwrap();
        bytes[0] ^= 0xff;
        fs::write(&path, &bytes).unwrap();
        assert!(!model_digest_matches(&dir, &file));

        fs::remove_dir_all(dir).unwrap();
    }

    fn create_sized_file(dir: &std::path::Path, file: &PpOcrModelFile) {
        File::create(dir.join(file.filename))
            .unwrap()
            .set_len(file.size_bytes)
            .unwrap();
    }

    fn temporary_test_directory(label: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "clipboard-ocr-models-{label}-{}-{unique}",
            std::process::id()
        ))
    }
}
