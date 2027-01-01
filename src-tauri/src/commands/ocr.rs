use std::path::Path;
use std::sync::{Arc, Mutex};

use tokio::io::AsyncWriteExt;

use serde::Serialize;
use tauri::{Emitter, Manager};

use crate::commands::lock::lock_state;
use crate::config::ConfigStore;
use crate::domain::FailedOcrTask;
use crate::ocr::{
    self, OCR_IDLE_RELEASE_NEVER, OcrEngine, OcrWorkerManager, PpOcrEngine, TesseractOcrEngine,
    WindowsOcrEngine,
};
use crate::storage::{Database, OcrRepository, StoragePaths};

pub fn configured_ppocr_model(config: &ConfigStore) -> &'static ocr::models::PpOcrModelSpec {
    ocr::models::model_spec(config.ppocr_model_variant()).unwrap_or_else(|| {
        crate::log_warn!(
            "[ocr] unsupported configured PP-OCR model variant '{}', using small",
            config.ppocr_model_variant()
        );
        ocr::models::default_model_spec()
    })
}

pub fn ocr_config_response(config: &ConfigStore) -> OcrConfigResponse {
    OcrConfigResponse {
        engine: config.ocr_engine().to_string(),
        tesseract_languages: config.tesseract_languages().to_string(),
        ppocr_model_variant: configured_ppocr_model(config).id.to_owned(),
        det_score_threshold: config.det_score_threshold(),
        det_box_threshold: config.det_box_threshold(),
        det_unclip_ratio: config.det_unclip_ratio(),
        idle_release_secs: config.ocr_idle_release_secs(),
    }
}

struct ResolvedOcrSettings {
    engine: String,
    model: &'static ocr::models::PpOcrModelSpec,
    score_threshold: f32,
    box_threshold: f32,
    unclip_ratio: f32,
    idle_release_secs: u64,
    tesseract_languages: String,
}

pub fn apply_ocr_runtime_settings(
    config: &Mutex<ConfigStore>,
    paths: &StoragePaths,
    worker: &OcrWorkerManager,
    update: OcrConfigUpdate,
) -> Result<OcrConfigResponse, String> {
    apply_ocr_runtime_settings_with(
        config,
        paths,
        worker,
        update,
        prepare_runtime_engine,
        |engine, database| worker.restart(engine, database),
    )
}

fn apply_ocr_runtime_settings_with(
    config: &Mutex<ConfigStore>,
    paths: &StoragePaths,
    worker: &OcrWorkerManager,
    update: OcrConfigUpdate,
    prepare: impl FnOnce(&ResolvedOcrSettings, &StoragePaths) -> Result<Arc<dyn OcrEngine>, String>,
    restart: impl FnOnce(Arc<dyn OcrEngine>, Arc<Database>) -> Result<(), String>,
) -> Result<OcrConfigResponse, String> {
    // Serialize the entire apply across manager clones, including partial
    // update resolution, probing, persistence and worker replacement. The
    // global config lock is still released before slow probes and joins.
    let _settings_apply = worker.lock_settings_apply();
    let resolved = {
        let cfg = lock_state(&config, "config lock poisoned")?;
        let engine = update.engine.unwrap_or_else(|| cfg.ocr_engine().to_owned());
        let model = match update.ppocr_model_variant {
            Some(variant) => ocr::models::model_spec(&variant)
                .ok_or_else(|| format!("unsupported PP-OCR model variant: {variant}"))?,
            None => configured_ppocr_model(&cfg),
        };
        ResolvedOcrSettings {
            engine,
            model,
            score_threshold: update
                .det_score_threshold
                .unwrap_or_else(|| cfg.det_score_threshold()),
            box_threshold: update
                .det_box_threshold
                .unwrap_or_else(|| cfg.det_box_threshold()),
            unclip_ratio: update
                .det_unclip_ratio
                .unwrap_or_else(|| cfg.det_unclip_ratio()),
            idle_release_secs: update
                .idle_release_secs
                .unwrap_or_else(|| cfg.ocr_idle_release_secs()),
            tesseract_languages: cfg.tesseract_languages().to_owned(),
        }
    };

    let runtime_engine = prepare(&resolved, paths)?;
    let database = Database::open(&paths.database).map_err(|e| e.to_string())?;

    let response = {
        let mut cfg = lock_state(&config, "config lock poisoned")?;
        cfg.set_ocr_settings(
            resolved.engine,
            resolved.model.id.to_owned(),
            resolved.score_threshold,
            resolved.box_threshold,
            resolved.unclip_ratio,
            resolved.idle_release_secs,
        )
        .map_err(|e| e.to_string())?;
        ocr_config_response(&cfg)
    };

    requeue_ocr_after_engine_ready(&database);
    restart(runtime_engine, Arc::new(database))?;
    Ok(response)
}

fn emit_ocr_config_changed(app: &tauri::AppHandle) {
    if let Err(error) = app.emit("ocr-config-changed", ()) {
        crate::log_error!("[ocr] failed to emit ocr-config-changed: {error}");
    }
}

/// Requeues images that could not be queued or retried while no OCR engine
/// was available. Best-effort: a bookkeeping failure must not block engine
/// activation.
fn requeue_ocr_after_engine_ready(database: &Database) {
    match database.enqueue_missing_ocr() {
        Ok(0) => {}
        Ok(count) => crate::log_event!("[ocr] queued {count} image(s) with no OCR task"),
        Err(error) => crate::log_error!("[ocr] failed to queue missing image OCR tasks: {error}"),
    }
    match database.requeue_unavailable_engine_ocr() {
        Ok(0) => {}
        Ok(count) => {
            crate::log_event!("[ocr] requeued {count} OCR task(s) after engine became available")
        }
        Err(error) => {
            crate::log_error!("[ocr] failed to requeue engine-unavailable OCR tasks: {error}")
        }
    }
}

fn prepare_runtime_engine(
    resolved: &ResolvedOcrSettings,
    paths: &StoragePaths,
) -> Result<Arc<dyn OcrEngine>, String> {
    let engine: Arc<dyn OcrEngine> = match resolved.engine.as_str() {
        "ppocr" => {
            let ppocr = PpOcrEngine::new(
                ocr::models::models_dir(&paths.storage),
                resolved.model,
                resolved.score_threshold,
                resolved.box_threshold,
                resolved.unclip_ratio,
                u32::try_from(resolved.idle_release_secs).unwrap_or(OCR_IDLE_RELEASE_NEVER),
            );
            if !ppocr.is_available() {
                return Err(format!(
                    "PP-OCR {} model files are not installed",
                    resolved.model.id
                ));
            }
            Arc::new(ppocr)
        }
        "tesseract" if TesseractOcrEngine::is_available() => Arc::new(
            TesseractOcrEngine::with_languages(resolved.tesseract_languages.clone()),
        ),
        "tesseract" => return Err("Tesseract is not available".to_owned()),
        _ => return Err(format!("unsupported OCR engine: {}", resolved.engine)),
    };
    Ok(engine)
}

#[tauri::command]
pub async fn get_ocr_status(app: tauri::AppHandle) -> Result<OcrStatusInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Database>();
        let config = app.state::<Mutex<ConfigStore>>();
        let paths = app.state::<StoragePaths>();
        get_ocr_status_blocking(database.inner(), config.inner(), paths.inner())
    })
    .await
    .map_err(|error| format!("OCR status task join failed: {error}"))?
}

/// Whether the running OCR worker has a usable engine with the saved
/// settings. Mirrors the startup fallback: the configured PP-OCR model or any
/// available Tesseract installation, then the zero-download Windows OS OCR
/// fallback. Another installed PP-OCR variant does not help when a different
/// variant is selected and the fallbacks are missing.
fn engine_is_usable(
    engine: &str,
    ppocr_available: bool,
    tesseract_available: bool,
    windows_ocr_available: bool,
) -> bool {
    (engine == "ppocr" && ppocr_available) || tesseract_available || windows_ocr_available
}

fn get_ocr_status_blocking(
    database: &Database,
    config: &Mutex<ConfigStore>,
    paths: &StoragePaths,
) -> Result<OcrStatusInfo, String> {
    let pending = database.count_pending_ocr().map_err(|e| e.to_string())?;
    let completed = database.count_completed_ocr().map_err(|e| e.to_string())?;
    let failed = database.count_failed_ocr().map_err(|e| e.to_string())?;
    // Read everything that needs the config, then release the lock before
    // probing engines: `TesseractOcrEngine::is_available` spawns a process,
    // which must not hold the global config lock.
    let (engine, model, installed_variants, ppocr_available) = {
        let cfg = lock_state(&config, "config lock poisoned")?;
        let engine = cfg.ocr_engine().to_string();
        let models_dir = ocr::models::models_dir(&paths.storage);
        let model = configured_ppocr_model(&cfg);
        let installed_variants = ocr::models::installed_model_variants(&models_dir);
        let ppocr_available = ocr::models::model_is_installed(&models_dir, model);
        (engine, model, installed_variants, ppocr_available)
    };
    let tesseract_available = TesseractOcrEngine::is_available();
    let windows_ocr_available = WindowsOcrEngine::is_available();
    let engine_available = match engine.as_str() {
        "ppocr" => ppocr_available,
        "tesseract" => tesseract_available,
        _ => false,
    };
    let usable_engine = engine_is_usable(
        &engine,
        ppocr_available,
        tesseract_available,
        windows_ocr_available,
    );

    Ok(OcrStatusInfo {
        total_tasks: pending.saturating_add(completed).saturating_add(failed),
        pending_tasks: pending,
        completed_tasks: completed,
        failed_tasks: failed,
        tesseract_available,
        ppocr_available,
        has_engine: tesseract_available || windows_ocr_available || !installed_variants.is_empty(),
        engine_available,
        usable_engine,
        engine,
        ppocr_model_variant: model.id.to_owned(),
        installed_variants,
    })
}

#[tauri::command]
pub fn get_ocr_config(
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<OcrConfigResponse, String> {
    let config = lock_state(&config, "config lock poisoned")?;
    Ok(ocr_config_response(&config))
}

const FAILED_OCR_LIST_DEFAULT_LIMIT: u32 = 50;
const FAILED_OCR_LIST_MAX_LIMIT: u32 = 200;

fn failed_ocr_list_limit(limit: Option<u32>) -> u32 {
    limit
        .unwrap_or(FAILED_OCR_LIST_DEFAULT_LIMIT)
        .clamp(1, FAILED_OCR_LIST_MAX_LIMIT)
}

#[tauri::command]
pub async fn list_failed_ocr(
    app: tauri::AppHandle,
    limit: Option<u32>,
) -> Result<Vec<FailedOcrTask>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Database>();
        list_failed_ocr_blocking(database.inner(), limit)
    })
    .await
    .map_err(|error| format!("Failed OCR list task join failed: {error}"))?
}

fn list_failed_ocr_blocking(
    database: &Database,
    limit: Option<u32>,
) -> Result<Vec<FailedOcrTask>, String> {
    database
        .list_failed_ocr(failed_ocr_list_limit(limit))
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn retry_failed_ocr(
    app: tauri::AppHandle,
    ids: Option<Vec<String>>,
) -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Database>();
        retry_failed_ocr_blocking(database.inner(), ids.as_deref())
    })
    .await
    .map_err(|error| format!("Failed OCR retry task join failed: {error}"))?
}

fn retry_failed_ocr_blocking(database: &Database, ids: Option<&[String]>) -> Result<u64, String> {
    database
        .retry_failed_ocr(ids)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_ocr_config(
    app: tauri::AppHandle,
    settings: OcrConfigUpdate,
) -> Result<OcrConfigResponse, String> {
    if settings.engine.is_none() {
        return Err("OCR engine is required".to_owned());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let response = {
            let config = app.state::<Mutex<ConfigStore>>();
            let paths = app.state::<StoragePaths>();
            let worker = app.state::<OcrWorkerManager>();
            apply_ocr_runtime_settings(config.inner(), paths.inner(), worker.inner(), settings)?
        };
        emit_ocr_config_changed(&app);
        Ok::<OcrConfigResponse, String>(response)
    })
    .await
    .map_err(|error| format!("OCR config task join failed: {error}"))?
}

#[tauri::command]
pub async fn restart_ocr_engine(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        {
            let config = app.state::<Mutex<ConfigStore>>();
            let paths = app.state::<StoragePaths>();
            let worker = app.state::<OcrWorkerManager>();
            apply_ocr_runtime_settings(
                config.inner(),
                paths.inner(),
                worker.inner(),
                OcrConfigUpdate::default(),
            )?;
        }
        emit_ocr_config_changed(&app);
        Ok::<(), String>(())
    })
    .await
    .map_err(|error| format!("OCR restart task join failed: {error}"))?
}

#[tauri::command]
pub async fn install_ppocr(
    app: tauri::AppHandle,
    paths: tauri::State<'_, StoragePaths>,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    worker: tauri::State<'_, OcrWorkerManager>,
    variant: String,
) -> Result<String, String> {
    // `worker` is injected by Tauri's command contract; activation reacquires
    // it via app.state() inside the blocking task, so mark the guard used here.
    let _ = &worker;
    let model = ocr::models::model_spec(&variant)
        .ok_or_else(|| format!("unsupported PP-OCR model variant: {variant}"))?;

    // Model download is an explicit, user-initiated network fetch — the one
    // OCR exception to "fully offline". It must still respect the stricter
    // local-only privacy switch (same policy as update checks). The frontend
    // matches the "local-only mode is on" marker to show a localized message.
    {
        let config = lock_state(&config, "config lock poisoned")?;
        if config.privacy_local_only() {
            return Err(
                "local-only mode is on: downloading OCR models requires network access; \
                 turn it off in Settings -> Privacy"
                    .to_owned(),
            );
        }
    }

    let models_dir = ocr::models::models_dir(&paths.storage);
    tokio::fs::create_dir_all(&models_dir)
        .await
        .map_err(|e| e.to_string())?;

    let client = reqwest::Client::builder()
        .user_agent("clipboard-desktop")
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|e| format!("create client: {e}"))?;

    // Keep the directory lease through activation as well as all downloads.
    let _installation = download_ppocr_models(&client, &models_dir, model.files(), |progress| {
        if let Err(error) = app.emit("ppocr-download-progress", progress) {
            crate::log_error!("[ocr] failed to emit download progress: {error}");
        }
    })
    .await?;

    // Activation opens the database, persists settings and restarts the OCR
    // worker (which can block waiting for an in-flight recognition). Run it on
    // the blocking pool like set_ocr_config / restart_ocr_engine, not on the
    // tokio async worker.
    tauri::async_runtime::spawn_blocking(move || {
        let response = {
            let config = app.state::<Mutex<ConfigStore>>();
            let paths = app.state::<StoragePaths>();
            let worker = app.state::<OcrWorkerManager>();
            apply_ocr_runtime_settings(
                config.inner(),
                paths.inner(),
                worker.inner(),
                OcrConfigUpdate {
                    engine: Some("ppocr".to_owned()),
                    ppocr_model_variant: Some(model.id.to_owned()),
                    ..Default::default()
                },
            )?
        };
        emit_ocr_config_changed(&app);
        Ok::<OcrConfigResponse, String>(response)
    })
    .await
    .map_err(|error| format!("OCR activation task join failed: {error}"))??;

    Ok(format!(
        "PP-OCRv6 {} model installed and activated",
        model.id
    ))
}

#[tauri::command]
pub async fn check_ppocr_status(app: tauri::AppHandle) -> Result<PpOcrStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = app.state::<StoragePaths>();
        let config = app.state::<Mutex<ConfigStore>>();
        check_ppocr_status_blocking(paths.inner(), config.inner())
    })
    .await
    .map_err(|error| format!("PP-OCR status task join failed: {error}"))?
}

fn check_ppocr_status_blocking(
    paths: &StoragePaths,
    config: &Mutex<ConfigStore>,
) -> Result<PpOcrStatus, String> {
    let models_dir = ocr::models::models_dir(&paths.storage);
    // `configured_ppocr_model` returns a 'static spec, so the guard can be
    // released before the (spawning) availability probe.
    let active_model = {
        let config = lock_state(&config, "config lock poisoned")?;
        configured_ppocr_model(&config)
    };
    Ok(PpOcrStatus {
        available: ocr::models::model_is_installed(&models_dir, active_model),
        tesseract_available: TesseractOcrEngine::is_available(),
        active_variant: active_model.id.to_owned(),
        installed_variants: ocr::models::installed_model_variants(&models_dir),
    })
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PpOcrDownloadProgress {
    filename: String,
    label: String,
    current: u64,
    total: u64,
    percentage: f64,
}

async fn download_ppocr_file(
    client: &reqwest::Client,
    models_dir: &Path,
    model_file: ocr::models::PpOcrModelFile,
    progress: &mut impl FnMut(PpOcrDownloadProgress),
) -> Result<(), String> {
    if ocr::models::model_file_is_installed(models_dir, &model_file) {
        // Trust-on-first-use integrity: when we recorded a digest at install
        // time, re-verify the on-disk file before trusting it. A mismatch
        // (corruption or replacement) forces a fresh download.
        if ocr::models::model_digest_matches(models_dir, &model_file) {
            return Ok(());
        }
        crate::log_warn!(
            "[ocr] {} no longer matches its recorded digest; redownloading",
            model_file.filename
        );
        let _ = tokio::fs::remove_file(models_dir.join(model_file.filename)).await;
    }

    let destination = models_dir.join(model_file.filename);
    let temporary = models_dir.join(format!("{}.part", model_file.filename));
    if tokio::fs::try_exists(&temporary).await.unwrap_or(false) {
        tokio::fs::remove_file(&temporary)
            .await
            .map_err(|e| format!("remove stale {}: {e}", temporary.display()))?;
    }

    progress(PpOcrDownloadProgress {
        filename: model_file.filename.to_owned(),
        label: model_file.label.to_owned(),
        current: 0,
        total: model_file.size_bytes,
        percentage: 0.0,
    });

    let mut response = client
        .get(model_file.url)
        .send()
        .await
        .map_err(|e| format!("download {}: {e}", model_file.filename))?
        .error_for_status()
        .map_err(|e| format!("download {}: {e}", model_file.filename))?;
    // The pinned asset size is also the disk budget, not merely an EOF
    // integrity check. A changed server body must not fill the model volume.
    let total = model_file.size_bytes;
    if let Some(declared) = response.content_length()
        && declared > total
    {
        return Err(format!(
            "downloaded {} has unexpected size: expected {}, declared {}",
            model_file.filename, total, declared
        ));
    }
    let mut file = tokio::fs::File::create(&temporary)
        .await
        .map_err(|e| e.to_string())?;
    let mut downloaded = 0u64;
    // Throttle progress events to one per integer percentage. A 100+ MB model
    // arrives in KB-sized chunks, so emitting every chunk produced thousands
    // of IPC round-trips and Svelte invalidations for the same displayed value.
    // Each whole percentage (including 0% and 100%) is still reported once.
    let mut last_reported_pct: i64 = -2;

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("download {}: {e}", model_file.filename))?
    {
        // Check before writing the chunk, including chunked/close-delimited
        // responses. Subtraction avoids overflowing a cumulative byte count.
        if chunk.len() as u64 > total.saturating_sub(downloaded) {
            drop(file);
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(format!(
                "downloaded {} exceeds expected size: {}",
                model_file.filename, total
            ));
        }
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        // tokio's fs File may buffer the write and complete the future before
        // the bytes reach the filesystem. Flush before reporting progress so
        // the reported byte count is always visible on disk — resumable
        // downloads and tests rely on that ordering.
        file.flush().await.map_err(|e| e.to_string())?;
        let percentage = if total > 0 {
            (downloaded as f64 / total as f64) * 100.0
        } else {
            -1.0
        };
        let pct_bucket = percentage.floor() as i64;
        // Unknown-length downloads (percentage -1) still report every chunk;
        // known-length ones report only when the displayed percent advances.
        if total == 0 || pct_bucket != last_reported_pct {
            last_reported_pct = pct_bucket;
            progress(PpOcrDownloadProgress {
                filename: model_file.filename.to_owned(),
                label: model_file.label.to_owned(),
                current: downloaded,
                total,
                percentage,
            });
        }
    }

    file.flush().await.map_err(|e| e.to_string())?;
    file.sync_all().await.map_err(|e| e.to_string())?;
    drop(file);

    if downloaded != model_file.size_bytes {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(format!(
            "downloaded {} has unexpected size: expected {}, got {}",
            model_file.filename, model_file.size_bytes, downloaded
        ));
    }
    // Verify the downloaded bytes against the pinned upstream digest before
    // activating them: a replaced release asset, an intercepted TLS stream, or
    // corruption must never reach the native ONNX runtime.
    let temporary_for_hash = temporary.clone();
    let expected_sha256 = model_file.sha256;
    // One hash pass both verifies the pinned digest and retains the exact
    // bytes for the TOFU sidecar, avoiding a second full read after rename.
    let verified_digest = tauri::async_runtime::spawn_blocking(move || {
        ocr::models::compute_and_verify_sha256(&temporary_for_hash, expected_sha256)
    })
    .await
    .map_err(|e| format!("verify {} digest: {e}", model_file.filename))?
    .map_err(|e| format!("verify {} digest: {e}", model_file.filename))?;
    let Some(digest) = verified_digest else {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(format!(
            "downloaded {} failed SHA-256 verification",
            model_file.filename
        ));
    };
    if tokio::fs::try_exists(&destination).await.unwrap_or(false) {
        tokio::fs::remove_file(&destination)
            .await
            .map_err(|e| format!("replace {}: {e}", destination.display()))?;
    }
    tokio::fs::rename(&temporary, &destination)
        .await
        .map_err(|e| format!("install {}: {e}", model_file.filename))?;

    // Pin the downloaded bytes trust-on-first-use so future installs can
    // detect on-disk corruption without maintaining upstream hash pins.
    let models_dir_owned = models_dir.to_path_buf();
    let digest_result = tauri::async_runtime::spawn_blocking(move || {
        ocr::models::record_model_digest_with_hash(&models_dir_owned, &model_file, digest)
    })
    .await
    .map_err(|e| format!("record {} digest: {e}", model_file.filename))?;
    digest_result.map_err(|e| format!("record {} digest: {e}", model_file.filename))?;

    Ok(())
}

async fn download_ppocr_models(
    client: &reqwest::Client,
    models_dir: &Path,
    files: impl IntoIterator<Item = ocr::models::PpOcrModelFile>,
    mut progress: impl FnMut(PpOcrDownloadProgress),
) -> Result<std::fs::File, String> {
    // Settings panels are remounted while their IPC keeps running. A local
    // button guard cannot own the shared .part paths, and other processes may
    // use this same configured model directory too.
    let directory = models_dir.to_path_buf();
    let installation = tauri::async_runtime::spawn_blocking(move || {
        let directory = std::fs::canonicalize(directory).map_err(|e| e.to_string())?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(".ppocr-install.lock"))
            .map_err(|e| format!("open model installation lock: {e}"))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                Err("PP-OCR model installation is already in progress".to_owned())
            }
            Err(std::fs::TryLockError::Error(error)) => {
                Err(format!("lock model installation: {error}"))
            }
        }
    })
    .await
    .map_err(|e| format!("model installation lock task join failed: {e}"))??;
    for model_file in files {
        download_ppocr_file(client, models_dir, model_file, &mut progress).await?;
    }
    // Never unlink the lock file: another process may already own that inode.
    Ok(installation)
}

#[cfg(test)]
mod download_tests;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrStatusInfo {
    total_tasks: u64,
    pending_tasks: u64,
    completed_tasks: u64,
    failed_tasks: u64,
    tesseract_available: bool,
    ppocr_available: bool,
    has_engine: bool,
    engine_available: bool,
    usable_engine: bool,
    engine: String,
    ppocr_model_variant: String,
    installed_variants: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrConfigResponse {
    engine: String,
    tesseract_languages: String,
    det_score_threshold: f32,
    det_box_threshold: f32,
    det_unclip_ratio: f32,
    ppocr_model_variant: String,
    idle_release_secs: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PpOcrStatus {
    available: bool,
    tesseract_available: bool,
    active_variant: String,
    installed_variants: Vec<&'static str>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OcrConfigUpdate {
    engine: Option<String>,
    ppocr_model_variant: Option<String>,
    det_score_threshold: Option<f32>,
    det_box_threshold: Option<f32>,
    det_unclip_ratio: Option<f32>,
    idle_release_secs: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    use crate::config::ConfigStore;
    use crate::ocr::NoopOcrEngine;
    use crate::storage::{Database, StoragePaths};

    /// A fresh project root with a real config store, storage layout, and a
    /// worker driven by the noop engine. Every probe-reachable engine surface
    /// is empty, so PP-OCR is deterministically "not installed" and the tests
    /// only exercise branches that run before any child process spawn.
    struct OcrFixture {
        root: PathBuf,
        config: Mutex<ConfigStore>,
        paths: StoragePaths,
        worker: OcrWorkerManager,
    }

    impl OcrFixture {
        /// Stops the worker (joining the thread and releasing its database
        /// handle) before removing the tree — on Windows an open SQLite file
        /// makes `remove_dir_all` fail.
        fn cleanup(self) {
            self.worker.stop();
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn fixture(name: &str) -> OcrFixture {
        let root =
            std::env::temp_dir().join(format!("clipboard-ocr-cmd-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let config = ConfigStore::load(&root).unwrap();
        let paths = StoragePaths::initialize(root.join("storage")).unwrap();
        let database = Database::open(&paths.database).unwrap();
        let worker = OcrWorkerManager::start(Arc::new(NoopOcrEngine), Arc::new(database)).unwrap();
        OcrFixture {
            root,
            config: Mutex::new(config),
            paths,
            worker,
        }
    }

    fn image_item_with(id: &str, title: &str, created_at_ms: i64) -> crate::domain::ClipboardItem {
        crate::domain::ClipboardItem {
            id: id.to_owned(),
            kind: crate::domain::ClipboardKind::Image,
            title: title.to_owned(),
            text_content: None,
            html_content: None,
            rtf_content: None,
            resource_path: Some(format!("{id}.png")),
            preview_path: None,
            content_hash: format!("{id}-hash"),
            source_app: None,
            icon_path: None,
            size_bytes: 1,
            created_at_ms,
            last_used_at_ms: None,
            is_favorite: false,
            metadata_json: None,
        }
    }

    fn failed_ocr_result(id: &str, error: &str, created_at_ms: i64) -> crate::domain::OcrResult {
        crate::domain::OcrResult {
            item_id: id.to_owned(),
            status: crate::domain::OcrStatus::Failed,
            engine: String::new(),
            model_version: String::new(),
            language: None,
            full_text: String::new(),
            blocks: Vec::new(),
            image_hash: format!("{id}-hash"),
            created_at_ms,
            completed_at_ms: None,
            error_message: Some(error.to_owned()),
        }
    }

    struct SettingsEngine(String);

    impl OcrEngine for SettingsEngine {
        fn name(&self) -> &'static str {
            "settings-test"
        }
        fn model_version(&self) -> &str {
            &self.0
        }
        fn recognize(&self, _: &ocr::OcrInput) -> Result<ocr::OcrOutput, ocr::OcrEngineError> {
            Ok(ocr::OcrOutput {
                language: None,
                full_text: self.0.clone(),
                blocks: Vec::new(),
            })
        }
    }

    fn settings_engine(
        settings: &ResolvedOcrSettings,
        _: &StoragePaths,
    ) -> Result<Arc<dyn OcrEngine>, String> {
        Ok(Arc::new(SettingsEngine(format!(
            "score-{}",
            settings.score_threshold
        ))))
    }

    fn score_update(value: f32) -> OcrConfigUpdate {
        OcrConfigUpdate {
            det_score_threshold: Some(value),
            ..Default::default()
        }
    }

    #[test]
    fn concurrent_applies_cannot_restart_an_older_engine_after_a_newer_save() {
        use crate::storage::ClipboardRepository;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        let fixture = fixture("apply-order");
        let config = &fixture.config;
        let paths = &fixture.paths;
        let manager = &fixture.worker;
        let second_manager = manager.clone();
        let (saved_tx, saved_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (prepared_tx, prepared_rx) = mpsc::channel();
        let entered_early = std::thread::scope(|scope| {
            let first = scope.spawn(move || {
                apply_ocr_runtime_settings_with(
                    config,
                    paths,
                    manager,
                    score_update(0.4),
                    settings_engine,
                    |engine, database| {
                        saved_tx.send(()).unwrap();
                        release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                        manager.restart(engine, database)
                    },
                )
            });
            saved_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            // A is between persistence and restart, with the global config
            // lock free. B uses another clone of the same manager.
            assert_eq!(config.try_lock().unwrap().det_score_threshold(), 0.4);
            let second = scope.spawn(move || {
                apply_ocr_runtime_settings_with(
                    config,
                    paths,
                    &second_manager,
                    score_update(0.9),
                    |settings, paths| {
                        prepared_tx.send(()).unwrap();
                        settings_engine(settings, paths)
                    },
                    |engine, database| second_manager.restart(engine, database),
                )
            });
            let entered_early = prepared_rx.recv_timeout(Duration::from_millis(100)).is_ok();
            release_tx.send(()).unwrap();
            assert_eq!(first.join().unwrap().unwrap().det_score_threshold, 0.4);
            assert_eq!(second.join().unwrap().unwrap().det_score_threshold, 0.9);
            entered_early
        });
        assert!(
            !entered_early,
            "a newer apply overtook the saved older apply"
        );
        assert_eq!(config.lock().unwrap().det_score_threshold(), 0.9);
        assert_eq!(
            ConfigStore::load(&fixture.root)
                .unwrap()
                .det_score_threshold(),
            0.9
        );

        // Verify the actual replacement worker, not only the returned config.
        let database = Database::open(&paths.database).unwrap();
        database
            .save_item(&crate::domain::ClipboardItem {
                id: "settings-image".into(),
                kind: crate::domain::ClipboardKind::Image,
                title: "settings-image.png".into(),
                text_content: None,
                html_content: None,
                rtf_content: None,
                resource_path: Some("synthetic.png".into()),
                preview_path: None,
                content_hash: "settings-image-hash".into(),
                source_app: None,
                icon_path: None,
                size_bytes: 1,
                created_at_ms: 100,
                last_used_at_ms: None,
                is_favorite: false,
                metadata_json: None,
            })
            .unwrap();
        database.enqueue_ocr("settings-image").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = database.get_ocr_result("settings-image").unwrap()
                && result.status == crate::domain::OcrStatus::Completed
            {
                assert_eq!(result.model_version, "score-0.9");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "replacement worker did not process the image"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(database);
        fixture.cleanup();
    }

    #[test]
    fn a_failed_save_does_not_restart_and_releases_the_apply_gate() {
        let fixture = fixture("apply-save-failure");
        let before = fixture.config.lock().unwrap().det_score_threshold();
        fs::rename(fixture.root.join("conf"), fixture.root.join("saved-conf")).unwrap();
        let restarted = std::sync::atomic::AtomicBool::new(false);
        assert!(
            apply_ocr_runtime_settings_with(
                &fixture.config,
                &fixture.paths,
                &fixture.worker,
                score_update(0.4),
                settings_engine,
                |_, _| {
                    restarted.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                },
            )
            .is_err()
        );
        assert!(!restarted.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(fixture.config.lock().unwrap().det_score_threshold(), before);
        fs::rename(fixture.root.join("saved-conf"), fixture.root.join("conf")).unwrap();
        assert_eq!(
            apply_ocr_runtime_settings_with(
                &fixture.config,
                &fixture.paths,
                &fixture.worker,
                score_update(0.4),
                settings_engine,
                |engine, database| fixture.worker.restart(engine, database),
            )
            .unwrap()
            .det_score_threshold,
            0.4
        );
        fixture.cleanup();
    }

    #[test]
    fn configured_ppocr_model_falls_back_to_default_for_unknown_variant() {
        let fixture = fixture("fallback");
        let mut cfg = fixture.config.lock().unwrap();
        cfg.set_ocr_settings(
            "ppocr".to_owned(),
            "bogus-variant".to_owned(),
            0.5,
            0.3,
            1.6,
            600,
        )
        .unwrap();
        assert_eq!(
            configured_ppocr_model(&cfg).id,
            ocr::models::default_model_spec().id,
            "an unsupported saved variant must not crash the status path"
        );
        drop(cfg);
        fixture.cleanup();
    }

    #[test]
    fn ocr_config_response_reflects_saved_settings() {
        let fixture = fixture("response");
        let mut cfg = fixture.config.lock().unwrap();
        cfg.set_ocr_settings(
            "ppocr".to_owned(),
            "medium".to_owned(),
            0.42,
            0.31,
            1.7,
            600,
        )
        .unwrap();
        let response = ocr_config_response(&cfg);
        assert_eq!(response.engine, "ppocr");
        assert_eq!(response.ppocr_model_variant, "medium");
        assert_eq!(response.det_score_threshold, 0.42);
        assert_eq!(response.det_box_threshold, 0.31);
        assert_eq!(response.det_unclip_ratio, 1.7);
        assert_eq!(response.idle_release_secs, 600);
        assert_eq!(response.tesseract_languages, cfg.tesseract_languages());
        drop(cfg);
        fixture.cleanup();
    }

    #[test]
    fn apply_rejects_unsupported_engine_without_touching_config() {
        let fixture = fixture("bad-engine");
        let update = OcrConfigUpdate {
            engine: Some("bogus".to_owned()),
            ..Default::default()
        };
        let error =
            apply_ocr_runtime_settings(&fixture.config, &fixture.paths, &fixture.worker, update)
                .unwrap_err();
        assert!(error.contains("unsupported OCR engine"), "{error}");
        assert_ne!(
            fixture.config.lock().unwrap().ocr_engine(),
            "bogus",
            "a rejected update must not persist"
        );
        fixture.cleanup();
    }

    #[test]
    fn apply_rejects_unknown_ppocr_variant_without_touching_config() {
        let fixture = fixture("bad-variant");
        let (initial_engine, initial_variant) = {
            let cfg = fixture.config.lock().unwrap();
            (
                cfg.ocr_engine().to_owned(),
                cfg.ppocr_model_variant().to_owned(),
            )
        };
        let update = OcrConfigUpdate {
            engine: Some("ppocr".to_owned()),
            ppocr_model_variant: Some("bogus".to_owned()),
            ..Default::default()
        };
        let error =
            apply_ocr_runtime_settings(&fixture.config, &fixture.paths, &fixture.worker, update)
                .unwrap_err();
        assert!(
            error.contains("unsupported PP-OCR model variant"),
            "{error}"
        );
        let cfg = fixture.config.lock().unwrap();
        assert_eq!(
            cfg.ocr_engine(),
            initial_engine,
            "a rejected variant must not change the engine"
        );
        assert_eq!(
            cfg.ppocr_model_variant(),
            initial_variant,
            "a rejected variant must not persist"
        );
        drop(cfg);
        fixture.cleanup();
    }

    #[test]
    fn apply_reports_missing_ppocr_models_before_persisting() {
        let fixture = fixture("missing-models");
        let (initial_engine, initial_variant) = {
            let cfg = fixture.config.lock().unwrap();
            (
                cfg.ocr_engine().to_owned(),
                cfg.ppocr_model_variant().to_owned(),
            )
        };
        let update = OcrConfigUpdate {
            engine: Some("ppocr".to_owned()),
            ppocr_model_variant: Some("medium".to_owned()),
            ..Default::default()
        };
        let error =
            apply_ocr_runtime_settings(&fixture.config, &fixture.paths, &fixture.worker, update)
                .unwrap_err();
        assert!(
            error.contains("model files are not installed"),
            "a fresh storage layout has no model files: {error}"
        );
        let cfg = fixture.config.lock().unwrap();
        assert_eq!(
            cfg.ocr_engine(),
            initial_engine,
            "activation must wait until the probe passes"
        );
        assert_eq!(
            cfg.ppocr_model_variant(),
            initial_variant,
            "a failed probe must not switch the saved model variant"
        );
        drop(cfg);
        fixture.cleanup();
    }

    #[test]
    fn ocr_status_counts_zero_tasks_on_a_fresh_database() {
        let fixture = fixture("status");
        let database = Database::open(&fixture.paths.database).unwrap();
        let status = get_ocr_status_blocking(&database, &fixture.config, &fixture.paths).unwrap();
        assert_eq!(status.total_tasks, 0);
        assert_eq!(status.pending_tasks, 0);
        assert_eq!(status.completed_tasks, 0);
        assert_eq!(status.failed_tasks, 0);
        assert!(status.installed_variants.is_empty());
        assert!(!status.ppocr_available);
        assert!(
            !status.engine_available,
            "no model files are installed and the default engine is ppocr"
        );
        assert_eq!(status.engine, "ppocr");
        let windows_ocr_available = WindowsOcrEngine::is_available();
        assert_eq!(
            status.has_engine,
            status.tesseract_available || windows_ocr_available,
            "with no installed variants the fallback flag covers Tesseract and Windows OCR availability"
        );
        assert_eq!(
            status.usable_engine,
            status.tesseract_available || windows_ocr_available
        );
        drop(database);
        fixture.cleanup();
    }

    #[test]
    fn usable_engine_mirrors_startup_engine_fallback() {
        assert!(engine_is_usable("ppocr", true, false, false));
        assert!(engine_is_usable("ppocr", false, true, false));
        assert!(engine_is_usable("ppocr", false, false, true));
        assert!(!engine_is_usable("ppocr", false, false, false));
        assert!(engine_is_usable("tesseract", false, true, false));
        assert!(engine_is_usable("tesseract", false, false, true));
        assert!(
            !engine_is_usable("tesseract", true, false, false),
            "installed PP-OCR models do not make a missing Tesseract engine usable"
        );
    }

    #[test]
    fn activating_an_engine_requeues_missing_and_engine_failed_images() {
        use crate::domain::OcrStatus;
        use crate::storage::ClipboardRepository;
        let fixture = fixture("requeue-on-ready");
        fixture.worker.stop();
        let database = Database::open(&fixture.paths.database).unwrap();
        database
            .save_item(&image_item_with("missing", "missing.png", 100))
            .unwrap();
        database
            .save_item(&image_item_with("noop-failed", "noop-failed.png", 200))
            .unwrap();
        database
            .save_ocr_result(&failed_ocr_result(
                "noop-failed",
                "no OCR engine configured — install tesseract or configure PP-OCR",
                200,
            ))
            .unwrap();
        drop(database);

        let worker = fixture.worker.clone();
        apply_ocr_runtime_settings_with(
            &fixture.config,
            &fixture.paths,
            &fixture.worker,
            score_update(0.4),
            settings_engine,
            |engine, database| worker.restart(engine, database),
        )
        .unwrap();

        let database = Database::open(&fixture.paths.database).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let completed = ["missing", "noop-failed"].into_iter().all(|id| {
                database
                    .get_ocr_result(id)
                    .ok()
                    .flatten()
                    .is_some_and(|result| result.status == OcrStatus::Completed)
            });
            if completed {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "engine activation did not requeue both OCR rows"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        drop(database);
        fixture.cleanup();
    }

    #[test]
    fn lists_and_retries_failed_ocr_tasks_through_command_helpers() {
        use crate::domain::OcrStatus;
        use crate::storage::ClipboardRepository;

        let fixture = fixture("failed-list");
        fixture.worker.stop();
        let database = Database::open(&fixture.paths.database).unwrap();
        for (id, title, created, error) in [
            ("old", "old.png", 100, "old failure"),
            ("new", "new.png", 300, "new failure"),
        ] {
            database
                .save_item(&image_item_with(id, title, created))
                .unwrap();
            database
                .save_ocr_result(&failed_ocr_result(id, error, created))
                .unwrap();
        }
        let mut completed = image_item_with("completed", "completed.png", 400);
        completed.kind = crate::domain::ClipboardKind::Image;
        database.save_item(&completed).unwrap();
        database
            .save_ocr_result(&crate::domain::OcrResult {
                item_id: "completed".to_owned(),
                status: OcrStatus::Completed,
                engine: "test".to_owned(),
                model_version: "1".to_owned(),
                language: None,
                full_text: "done".to_owned(),
                blocks: Vec::new(),
                image_hash: "completed-hash".to_owned(),
                created_at_ms: 400,
                completed_at_ms: Some(500),
                error_message: None,
            })
            .unwrap();

        let listed = list_failed_ocr_blocking(&database, None).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|task| task.item_id.as_str())
                .collect::<Vec<_>>(),
            vec!["new", "old"]
        );
        assert_eq!(listed[0].title, "new.png");
        assert_eq!(listed[0].error_message.as_deref(), Some("new failure"));
        let serialized = serde_json::to_value(&listed[0]).unwrap();
        assert_eq!(serialized["itemId"], "new");
        assert_eq!(serialized["errorMessage"], "new failure");
        assert_eq!(
            list_failed_ocr_blocking(&database, Some(0)).unwrap().len(),
            1
        );
        assert_eq!(
            list_failed_ocr_blocking(&database, Some(u32::MAX))
                .unwrap()
                .len(),
            2
        );

        let selected = vec!["old".to_owned(), "completed".to_owned()];
        assert_eq!(
            retry_failed_ocr_blocking(&database, Some(&selected)).unwrap(),
            1
        );
        assert_eq!(
            database.get_ocr_result("old").unwrap().unwrap().status,
            OcrStatus::Pending
        );
        assert_eq!(database.count_failed_ocr().unwrap(), 1);
        assert_eq!(retry_failed_ocr_blocking(&database, None).unwrap(), 1);
        assert_eq!(database.count_failed_ocr().unwrap(), 0);
        assert_eq!(retry_failed_ocr_blocking(&database, None).unwrap(), 0);
        drop(database);
        fixture.cleanup();
    }

    #[test]
    fn ppocr_status_is_unavailable_without_models() {
        let fixture = fixture("ppocr-status");
        let status = check_ppocr_status_blocking(&fixture.paths, &fixture.config).unwrap();
        assert!(!status.available);
        assert!(status.installed_variants.is_empty());
        assert_eq!(status.active_variant, ocr::models::default_model_spec().id);
        fixture.cleanup();
    }
}
