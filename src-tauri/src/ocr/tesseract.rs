use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{OcrEngine, OcrEngineError, OcrInput, OcrOutput};

/// Per-image cap so a hung `tesseract` process cannot stall the OCR worker
/// queue forever.
const RECOGNIZE_TIMEOUT: Duration = Duration::from_secs(120);
/// Cap for `--version` probes. They run while callers may hold the global
/// config lock (`apply_ocr_runtime_settings`), so a hung binary must not
/// block every config-dependent command forever.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a `tesseract --version` probe result stays trusted. The status
/// command is polled every few seconds while the OCR settings panel is open,
/// and each uncached probe spawns a process, so the result is memoized
/// briefly instead of re-probing per call.
const AVAILABILITY_CACHE_TTL: Duration = Duration::from_secs(30);

/// Fallback languages when the stored value is blank or contains characters
/// outside the traineddata-stem alphabet. Passing an invalid `-l` value
/// would fail every recognition, bricking all OCR until the config is fixed.
const DEFAULT_LANGUAGES: &str = "chi_sim+eng";

/// Returns the stored languages when usable as a `tesseract -l` argument
/// (one or more `+`-joined traineddata stems), otherwise the default.
pub fn sanitize_languages(languages: &str) -> &str {
    let trimmed = languages.trim();
    if trimmed.is_empty() {
        return DEFAULT_LANGUAGES;
    }
    let valid = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '.'));
    if valid { trimmed } else { DEFAULT_LANGUAGES }
}

pub struct TesseractOcrEngine {
    languages: String,
    model_version: String,
}

impl TesseractOcrEngine {
    pub fn new() -> Self {
        let languages = "chi_sim+eng".to_string();
        let model_version = detect_tesseract_version().unwrap_or_else(|| "unknown".to_string());

        Self {
            languages,
            model_version,
        }
    }

    pub fn with_languages(languages: impl Into<String>) -> Self {
        let languages = sanitize_languages(&languages.into()).to_owned();
        let model_version = detect_tesseract_version().unwrap_or_else(|| "unknown".to_string());

        Self {
            languages,
            model_version,
        }
    }

    pub fn is_available() -> bool {
        cached_availability()
    }
}

impl Default for TesseractOcrEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl OcrEngine for TesseractOcrEngine {
    fn name(&self) -> &'static str {
        "tesseract"
    }

    fn model_version(&self) -> &str {
        &self.model_version
    }

    fn recognize(&self, input: &OcrInput) -> Result<OcrOutput, OcrEngineError> {
        let image_path = &input.image_path;

        if !image_path.exists() {
            return Err(OcrEngineError::new(format!(
                "image file not found: {}",
                image_path.display()
            )));
        }

        let output = run_tesseract_with_timeout(
            image_path.to_string_lossy().as_ref(),
            &self.languages,
            RECOGNIZE_TIMEOUT,
        )?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(OcrEngineError::new(format!(
                "tesseract exited with error: {}",
                stderr.trim()
            )));
        }

        let full_text = String::from_utf8_lossy(&output.stdout).trim().to_string();

        // Plain-text CLI output carries no geometry or confidence data, so no
        // per-line blocks are produced: fabricating plausible-looking boxes
        // (and a 0.0 confidence) would mislead any future block-level
        // consumer. Search and display rely on `full_text`.
        let blocks = Vec::new();

        Ok(OcrOutput {
            language: Some(self.languages.clone()),
            full_text,
            blocks,
        })
    }
}

/// Runs `tesseract` with the engine's fixed flags, killing the child if it
/// exceeds `timeout`. The child's stdout/stderr are drained on dedicated
/// threads so a recognition result larger than the OS pipe buffer cannot
/// deadlock the child on `write`; a hung process is killed and reported
/// instead of stalling the worker queue.
fn run_tesseract_with_timeout(
    image_path: &str,
    languages: &str,
    timeout: Duration,
) -> Result<std::process::Output, OcrEngineError> {
    let child = Command::new("tesseract")
        .arg(image_path)
        .arg("stdout")
        .arg("-l")
        .arg(languages)
        .arg("--psm")
        .arg("6")
        .arg("--oem")
        .arg("1")
        .arg("-c")
        .arg("tessedit_write_images=false")
        .arg("-c")
        .arg("load_system_dawg=false")
        .arg("-c")
        .arg("load_freq_dawg=false")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            OcrEngineError::new(format!(
                "failed to run tesseract (is it installed?): {error}"
            ))
        })?;

    wait_for_child_with_drain(child, timeout).map_err(OcrEngineError::new)
}

/// Waits for `child` up to `timeout` while draining stdout/stderr on separate
/// threads, killing it and returning an error on timeout or wait failure.
fn wait_for_child_with_drain(
    mut child: std::process::Child,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    // Drain both pipes concurrently. `try_wait` alone does not read them, so a
    // result larger than the pipe buffer would block the child in `write`
    // forever and only surface as a timeout after nothing was recognized.
    let stdout_reader = spawn_pipe_reader(child.stdout.take());
    let stderr_reader = spawn_pipe_reader(child.stderr.take());

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = join_pipe_reader(stdout_reader);
                    let _ = join_pipe_reader(stderr_reader);
                    return Err(format!("command timed out after {}s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = join_pipe_reader(stdout_reader);
                let _ = join_pipe_reader(stderr_reader);
                return Err(format!("failed to wait for command: {error}"));
            }
        }
    };

    let stdout = join_pipe_reader(stdout_reader).unwrap_or_default();
    let stderr = join_pipe_reader(stderr_reader).unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Reads a child pipe to EOF on its own thread so the parent can wait for the
/// process without the child blocking on a full pipe buffer.
fn spawn_pipe_reader<R>(pipe: Option<R>) -> Option<std::thread::JoinHandle<Vec<u8>>>
where
    R: Read + Send + 'static,
{
    pipe.map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            buffer
        })
    })
}

fn join_pipe_reader(handle: Option<std::thread::JoinHandle<Vec<u8>>>) -> Option<Vec<u8>> {
    handle.and_then(|handle| handle.join().ok())
}

/// Runs a short probe command, killing the child if it exceeds `timeout`.
/// A hung `tesseract` binary must not block the global config lock or the
/// status path forever.
fn run_probe_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Option<std::process::Output> {
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    // Drain both pipes while waiting; otherwise a probe that writes more
    // than the OS pipe buffer blocks in write and is misreported as a timeout.
    let stdout_reader = spawn_pipe_reader(child.stdout.take());
    let stderr_reader = spawn_pipe_reader(child.stderr.take());
    let started = Instant::now();
    loop {
        match child.try_wait().ok()? {
            Some(status) => {
                let stdout = join_pipe_reader(stdout_reader).unwrap_or_default();
                let stderr = join_pipe_reader(stderr_reader).unwrap_or_default();
                return Some(std::process::Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            None => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = join_pipe_reader(stdout_reader);
                    let _ = join_pipe_reader(stderr_reader);
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn detect_tesseract_version() -> Option<String> {
    let output = run_probe_with_timeout("tesseract", &["--version"], PROBE_TIMEOUT)?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let first_line = stdout.lines().next()?;
    let version = first_line.split_whitespace().nth(1).unwrap_or("unknown");
    Some(version.to_string())
}

/// Memoizes the last `tesseract --version` probe for `AVAILABILITY_CACHE_TTL`.
/// Callers include the status command, which the settings panel polls every
/// few seconds; without the memo each poll pays a process spawn plus up to
/// `PROBE_TIMEOUT` on a hung binary.
fn cached_availability() -> bool {
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((probed_at, available)) = *cache
        && probed_at.elapsed() < AVAILABILITY_CACHE_TTL
    {
        return available;
    }
    let available = run_probe_with_timeout("tesseract", &["--version"], PROBE_TIMEOUT)
        .is_some_and(|output| output.status.success());
    *cache = Some((Instant::now(), available));
    available
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    #[test]
    fn engine_has_name_and_version() {
        let engine = TesseractOcrEngine::new();
        assert_eq!(engine.name(), "tesseract");
        assert!(!engine.model_version().is_empty());
    }

    #[test]
    fn recognizes_missing_file_as_error() {
        let engine = TesseractOcrEngine::new();
        let input = OcrInput {
            item_id: "test".into(),
            image_path: PathBuf::from("/nonexistent/image.png"),
            image_hash: "abc".into(),
        };
        let result = engine.recognize(&input);
        assert!(result.is_err());
    }

    #[test]
    fn custom_languages() {
        let engine = TesseractOcrEngine::with_languages("chi_sim");
        assert_eq!(engine.name(), "tesseract");
    }

    #[test]
    fn sanitize_languages_keeps_valid_stems() {
        assert_eq!(sanitize_languages("chi_sim+eng"), "chi_sim+eng");
        assert_eq!(sanitize_languages("eng"), "eng");
    }

    #[test]
    fn sanitize_languages_falls_back_on_blank_or_invalid() {
        assert_eq!(sanitize_languages(""), DEFAULT_LANGUAGES);
        assert_eq!(sanitize_languages("   "), DEFAULT_LANGUAGES);
        assert_eq!(sanitize_languages("eng;rm -rf"), DEFAULT_LANGUAGES);
        assert_eq!(sanitize_languages("chi_sim|eng"), DEFAULT_LANGUAGES);
        // Shell metacharacters never reach the child process (Command::arg
        // bypasses the shell), but they still indicate a typo that would
        // fail every recognition, so they fall back too.
        assert_eq!(sanitize_languages("eng$HOME"), DEFAULT_LANGUAGES);
    }

    #[test]
    fn is_available_does_not_panic_when_tesseract_is_optional() {
        let _ = TesseractOcrEngine::is_available();
    }

    #[test]
    #[ignore = "subprocess fixture, invoked by the large-output drain test"]
    fn large_output_child_fixture() {
        let chunk = [b'x'; 16 * 1024];
        let mut stdout = std::io::stdout().lock();
        for _ in 0..64 {
            stdout.write_all(&chunk).unwrap();
        }
        stdout.flush().unwrap();
        let mut stderr = std::io::stderr().lock();
        for _ in 0..8 {
            stderr.write_all(&chunk).unwrap();
        }
        stderr.flush().unwrap();
    }

    #[test]
    fn drains_child_output_larger_than_the_pipe_buffer() {
        // A child whose pipes exceed the OS pipe buffer would deadlock in
        // `write` if the parent only polled `try_wait`. Draining both pipes
        // must let it finish and preserve the full output. Re-launching this
        // test binary avoids depending on the speed of a shell loop under
        // suite load.
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "ocr::tesseract::tests::large_output_child_fixture",
                "--ignored",
                "--nocapture",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let child = command.spawn().expect("spawn large-output child");
        let output =
            wait_for_child_with_drain(child, Duration::from_secs(30)).expect("child completes");
        assert!(output.status.success());
        let x_count = |bytes: &[u8]| bytes.iter().filter(|byte| **byte == b'x').count();
        assert!(
            x_count(&output.stdout) >= 64 * 16 * 1024,
            "expected drained stdout above the pipe buffer, got {} bytes",
            output.stdout.len()
        );
        assert!(
            x_count(&output.stderr) >= 8 * 16 * 1024,
            "expected drained stderr above the pipe buffer, got {} bytes",
            output.stderr.len()
        );
    }
}
