//! F37 — real-device Windows OCR verification (`#[ignore]`, NOT part of the CI gate).
//!
//! This is the first end-to-end check that Rune's own `clipboard-core` OCR path —
//! not a standalone PowerShell/WinRT probe — initialises a COM apartment on a
//! dedicated worker thread and actually recognises text through Windows.Media.Ocr.
//!
//! Why `#[ignore]`:
//! - It needs a Windows session with an installed recognizer language pack
//!   (this machine has only `zh-Hans-CN`); CI and non-Windows runners do not.
//! - It reads a real image file supplied through `RUNE_NATIVE_OCR_IMAGE` and is
//!   therefore an opt-in, human-invoked probe, never a default-gate test.
//!
//! Run (after generating a white-on-black PNG into the system temp dir):
//! ```powershell
//! $env:RUNE_NATIVE_OCR_IMAGE = 'C:\...\rune-f37-native-ocr-test.png'
//! cd rune
//! cargo test -p clipboard-core --test ocr_native -- --ignored --nocapture
//! ```
//!
//! Assertions stay deliberately lenient: Windows OCR is not perfect and the
//! installed language may not match the sample text. Passing proves the COM +
//! WinRT chain works and produced non-empty text, NOT a general recognition-rate
//! guarantee across languages or fonts.

use std::path::PathBuf;
use std::time::Instant;

#[cfg(target_os = "windows")]
#[test]
#[ignore = "real-device OCR: needs Windows + installed language pack + RUNE_NATIVE_OCR_IMAGE"]
fn native_ocr_recognises_text_image() {
    let image = std::env::var("RUNE_NATIVE_OCR_IMAGE").unwrap_or_else(|_| {
        panic!(
            "set RUNE_NATIVE_OCR_IMAGE to an absolute path of a text image before running \
             this ignored real-device test"
        )
    });
    let path = PathBuf::from(&image);
    assert!(path.is_file(), "image path does not exist: {path:?}");

    // The OCR wrapper blocks inside `IAsyncOperation::get()` and initialises COM
    // on the calling thread. Run it on a dedicated worker thread — exactly the
    // contract documented on `recognise_image_path_windows` — so this test also
    // proves the RAII COM guard works on a fresh, uninitialised thread.
    let started = Instant::now();
    let handle = std::thread::spawn(move || {
        clipboard_core::ocr::recognise_image_path_windows(&path)
    });
    let result = handle.join().expect("OCR worker thread panicked");
    let elapsed = started.elapsed();

    let result = result.expect("recognise_image_path_windows returned a hard error");
    println!("--- F37 native OCR evidence ---");
    println!("image        : {image}");
    println!("elapsed      : {elapsed:?}");
    println!("status       : {:?}", result.status);
    println!("engine       : {}", result.engine);
    println!("model_version: {:?}", result.model_version);
    println!("language     : {:?}", result.language);
    println!("blocks       : {}", result.blocks.len());
    println!("full_text    : {:?}", result.full_text);
    if let Some(error) = result.error_message.as_deref() {
        println!("error_message: {error}");
    }
    println!("-------------------------------");

    assert!(
        result.status == clipboard_core::ocr::OcrStatus::Completed,
        "OCR did not complete (status={:?}, error={:?})",
        result.status,
        result.error_message
    );
    assert_eq!(result.engine, clipboard_core::ocr::WINDOWS_OCR_ENGINE);
    assert!(
        !result.full_text.is_empty(),
        "OCR completed but full_text is empty"
    );

    // Lenient recognition check: OCR is imperfect and the installed language may
    // differ from the sample. Accept any expected token, or any non-trivial text
    // (>= 4 chars), which is enough to prove the chain produced real output.
    let tokens = ["你好", "12345", "Hello", "hello", "HELLO"];
    let matched: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|token| result.full_text.contains(token))
        .collect();
    println!("matched_tokens: {matched:?}");
    assert!(
        !matched.is_empty() || result.full_text.trim().chars().count() > 3,
        "no expected token matched and full_text too short: {:?}",
        result.full_text
    );
}
