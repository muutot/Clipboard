//! M6 update metadata: ADR-10/13.
//!
//! The released build checks GitHub/GitCode release APIs and opens the release page; 2.0 adds a
//! `latest.json` manifest with SHA-256-verified downloads. This module owns the *pure* part:
//! manifest parsing/validation, version comparison and release-source URLs. Network I/O and the
//! platform installers (NSIS/dmg/AppImage) stay in the app crate / CI; they cannot be executed in
//! this sandbox, so they are not claimed here.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The two release channels the released app already supports (ADR-13: all three locations carry
/// the same manifest; the client uses the selected source and never silently mixes them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReleaseSource {
    Github,
    Gitcode,
    Cdn,
}

impl ReleaseSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitcode => "gitcode",
            Self::Cdn => "cdn",
        }
    }

    /// The three locations that must publish byte-identical manifests (ADR-13).
    pub fn all() -> [Self; 3] {
        [Self::Github, Self::Gitcode, Self::Cdn]
    }
}

/// A single platform's asset in `latest.json` (ADR-10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub target: String,
    pub url: String,
    /// Lowercase hex SHA-256 of the asset bytes.
    pub sha256: String,
    pub size_bytes: u64,
}

/// The `latest.json` manifest published to all three channels (ADR-13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub prerelease: bool,
    pub notes: String,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    InvalidVersion(String),
    InvalidSha256(String),
    DuplicateTarget(String),
    InsecureUrl(String),
    UnsupportedPlatform(String),
    AssetNotFound(String),
    Io(String),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidVersion(value) => write!(f, "invalid version: {value}"),
            Self::InvalidSha256(value) => write!(f, "invalid sha256 for {value}"),
            Self::DuplicateTarget(target) => write!(f, "duplicate asset target: {target}"),
            Self::InsecureUrl(url) => write!(f, "asset URL must be https: {url}"),
            Self::UnsupportedPlatform(reason) => {
                write!(f, "unsupported update platform: {reason}")
            }
            Self::AssetNotFound(target) => write!(f, "no published asset for {target}"),
            Self::Io(reason) => write!(f, "manifest I/O failed: {reason}"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl Manifest {
    pub fn load(path: &std::path::Path) -> Result<Self, UpdateError> {
        let bytes = std::fs::read(path).map_err(|error| UpdateError::Io(error.to_string()))?;
        Self::load_from_bytes(&bytes)
    }

    /// Parses and validates manifest bytes, including bytes served by a mirror.
    pub fn load_from_bytes(bytes: &[u8]) -> Result<Self, UpdateError> {
        let manifest: Self =
            serde_json::from_slice(bytes).map_err(|error| UpdateError::Io(error.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Rejects a malformed manifest before any download is attempted.
    pub fn validate(&self) -> Result<(), UpdateError> {
        semver::Version::parse(&self.version)
            .map_err(|_| UpdateError::InvalidVersion(self.version.clone()))?;
        let mut targets = std::collections::BTreeSet::new();
        for asset in &self.assets {
            if !asset.url.starts_with("https://") {
                return Err(UpdateError::InsecureUrl(asset.url.clone()));
            }
            if asset.sha256.len() != 64 || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(UpdateError::InvalidSha256(asset.target.clone()));
            }
            if !targets.insert(asset.target.as_str()) {
                return Err(UpdateError::DuplicateTarget(asset.target.clone()));
            }
        }
        Ok(())
    }

    /// Convenience entry for the running platform: resolves the target from `platform.rs` so the
    /// update client never duplicates target strings.
    pub fn verify_current_asset(&self, bytes: &[u8]) -> Result<(), UpdateError> {
        let target = crate::platform::current_release_target().ok_or_else(|| {
            UpdateError::UnsupportedPlatform("no published update target for this platform".into())
        })?;
        self.verify_asset(target, bytes)
    }

    /// Verifies downloaded bytes against the manifest entry before an installer is ever started.
    /// Both the digest and the size are checked: a truncated download can find a matching hash by
    /// chance only in theory, but a size mismatch is a cheap, deterministic early rejection.
    pub fn verify_asset(&self, target: &str, bytes: &[u8]) -> Result<(), UpdateError> {
        let asset = self
            .asset_for(target)
            .ok_or_else(|| UpdateError::AssetNotFound(target.into()))?;
        if bytes.len() as u64 != asset.size_bytes {
            return Err(UpdateError::Io(format!(
                "{} size mismatch: {} bytes, expected {}",
                target,
                bytes.len(),
                asset.size_bytes
            )));
        }
        use sha2::{Digest, Sha256};
        let digest = hex_encode(Sha256::digest(bytes));
        if !asset.sha256.eq_ignore_ascii_case(&digest) {
            return Err(UpdateError::InvalidSha256(format!(
                "{} digest {digest} != {}",
                target, asset.sha256
            )));
        }
        Ok(())
    }

    /// Starts a streaming verification for one asset. A release installer can be hundreds of MiB,
    /// so the downloader feeds chunks instead of holding the whole file in memory. The returned
    /// verifier enforces the same size and digest contract as [`Self::verify_asset`].
    pub fn stream_verifier(&self, target: &str) -> Result<AssetVerifier, UpdateError> {
        let asset = self
            .asset_for(target)
            .ok_or_else(|| UpdateError::AssetNotFound(target.into()))?;
        Ok(AssetVerifier::new(
            target.to_owned(),
            asset.sha256.clone(),
            asset.size_bytes,
        ))
    }

    /// Serializes a validated manifest. Release CI publishes the same bytes to all three
    /// channels (ADR-13), so generation must reject a bad manifest before it can be mirrored.
    pub fn to_json_pretty(&self) -> Result<Vec<u8>, UpdateError> {
        self.validate()?;
        serde_json::to_vec_pretty(self).map_err(|error| UpdateError::Io(error.to_string()))
    }

    /// The asset for the current target, if published.
    pub fn asset_for(&self, target: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.target == target)
    }
}

/// Streaming counterpart to [`Manifest::verify_asset`] for large installers. Feed bytes as they
/// arrive from the network; `finish` fails closed if the size or digest does not match the manifest.
pub struct AssetVerifier {
    target: String,
    expected_sha256: String,
    expected_size: u64,
    hasher: sha2::Sha256,
    seen: u64,
    /// Set by any rejected `push`, so a caller that swallows the `Err` can never finish cleanly.
    failed: bool,
}

impl AssetVerifier {
    fn new(target: String, expected_sha256: String, expected_size: u64) -> Self {
        Self {
            target,
            expected_sha256,
            expected_size,
            hasher: <sha2::Sha256 as sha2::Digest>::new(),
            seen: 0,
            failed: false,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<(), UpdateError> {
        let Some(next) = self.seen.checked_add(chunk.len() as u64) else {
            self.failed = true;
            return Err(UpdateError::Io(format!("{} size overflow", self.target)));
        };
        if next > self.expected_size {
            self.failed = true;
            return Err(UpdateError::Io(format!(
                "{} exceeded expected size {} bytes",
                self.target, self.expected_size
            )));
        }
        sha2::Digest::update(&mut self.hasher, chunk);
        self.seen = next;
        Ok(())
    }

    pub fn finish(self) -> Result<(), UpdateError> {
        if self.failed {
            return Err(UpdateError::Io("verifier already failed".into()));
        }
        if self.seen != self.expected_size {
            return Err(UpdateError::Io(format!(
                "{} size mismatch: {} bytes, expected {}",
                self.target, self.seen, self.expected_size
            )));
        }
        let digest = hex_encode(sha2::Digest::finalize(self.hasher));
        if !self.expected_sha256.eq_ignore_ascii_case(&digest) {
            return Err(UpdateError::InvalidSha256(format!(
                "{} digest {digest} != {}",
                self.target, self.expected_sha256
            )));
        }
        Ok(())
    }
}

fn hex_encode(bytes: impl AsRef<[u8]>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// True when `latest` is strictly newer than `current`. Preview versions (`2.0.0-rune.N`) sort
/// below the matching stable release, so a preview never offers a downgrade to its own channel.
pub fn is_newer(current: &str, latest: &str) -> Result<bool, UpdateError> {
    let current =
        semver::Version::parse(current).map_err(|_| UpdateError::InvalidVersion(current.into()))?;
    let latest =
        semver::Version::parse(latest).map_err(|_| UpdateError::InvalidVersion(latest.into()))?;
    Ok(latest > current)
}

/// The pure decision produced from a fetched manifest: whether an update applies and, if so,
/// which asset the client should download and which mirror the manifest came from. Network I/O and
/// installation stay in the app layer; this type only resolves already-fetched facts so the
/// client never re-implements version/target/source precedence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePlan {
    pub available: bool,
    pub version: String,
    pub source: ReleaseSource,
    pub manifest_url: String,
    pub asset: Option<Asset>,
}

impl UpdatePlan {
    pub fn resolve(
        current_version: &str,
        source: ReleaseSource,
        manifest: &Manifest,
    ) -> Result<Self, UpdateError> {
        manifest.validate()?;
        let available = is_newer(current_version, &manifest.version)?;
        let manifest_url = manifest_urls(&manifest.version)
            .remove(&source)
            .ok_or_else(|| UpdateError::Io(format!("no manifest URL for {}", source.as_str())))?;
        // Never fall back to another platform's installer: offering a Windows exe to macOS would
        // be worse than reporting that no asset is published for this target.
        let asset = if available {
            crate::platform::current_release_target()
                .and_then(|target| manifest.asset_for(target).cloned())
        } else {
            None
        };
        Ok(Self {
            available,
            version: manifest.version.clone(),
            source,
            manifest_url,
            asset,
        })
    }

    /// The download URL for the selected asset, if an update applies to this platform.
    pub fn download_url(&self) -> Option<&str> {
        if self.available {
            self.asset.as_ref().map(|asset| asset.url.as_str())
        } else {
            None
        }
    }
}

/// The three mirror locations that must carry byte-identical `latest.json` files (ADR-13).
pub fn manifest_urls(version: &str) -> BTreeMap<ReleaseSource, String> {
    let mut map = BTreeMap::new();
    let file = format!("v{version}/latest.json");
    map.insert(
        ReleaseSource::Github,
        format!("https://github.com/muutot/Clipboard/releases/download/{file}"),
    );
    map.insert(
        ReleaseSource::Gitcode,
        format!("https://gitcode.com/m2u/Clipboard/releases/download/{file}"),
    );
    map.insert(
        ReleaseSource::Cdn,
        format!("https://cdn.clipboard.example.com/releases/{file}"),
    );
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(target: &str) -> Asset {
        Asset {
            target: target.into(),
            url: format!("https://example.com/{target}.exe"),
            sha256: "a".repeat(64),
            size_bytes: 1024,
        }
    }

    #[test]
    fn compares_versions_including_preview_prerelease() {
        assert!(is_newer("1.8.5", "2.0.0").expect("compare"));
        assert!(!is_newer("2.0.0", "1.8.5").expect("compare"));
        assert!(!is_newer("2.0.0", "2.0.0").expect("compare"));
        assert!(is_newer("2.0.0-rune.0", "2.0.0").expect("stable beats preview"));
    }

    #[test]
    fn preview_channel_upgrades_use_numeric_prerelease_order() {
        // `2.0.0-rune.10` must beat `2.0.0-rune.9`; string order would invert it.
        assert!(is_newer("2.0.0-rune.9", "2.0.0-rune.10").expect("numeric prerelease"));
        assert!(!is_newer("2.0.0-rune.10", "2.0.0-rune.9").expect("numeric prerelease"));
        assert!(!is_newer("2.0.0-rune.1", "2.0.0-rune.1").expect("same version"));
    }

    #[test]
    fn preview_user_is_offered_the_stable_release() {
        // Product decision: preview (2.0.0-rune.1) -> stable (2.0.0) is an intentional upgrade.
        // Semver orders a stable release above a prerelease with the same core version.
        let manifest = Manifest {
            version: "2.0.0".into(),
            prerelease: false,
            notes: "first stable".into(),
            assets: vec![asset("windows-x86_64")],
        };
        let plan =
            UpdatePlan::resolve("2.0.0-rune.1", ReleaseSource::Github, &manifest).expect("plan");
        assert!(
            plan.available,
            "stable release must be offered to a preview user"
        );
    }

    #[test]
    fn update_plan_resolves_source_and_only_the_current_target() {
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![asset("windows-x86_64"), asset("macos-aarch64")],
        };
        let plan = UpdatePlan::resolve("1.8.6", ReleaseSource::Github, &manifest).expect("plan");
        assert!(plan.available);
        assert_eq!(plan.source, ReleaseSource::Github);
        assert!(plan.manifest_url.contains("github.com/muutot/Clipboard"));
        assert_eq!(
            plan.asset.as_ref().map(|asset| asset.target.as_str()),
            crate::platform::current_release_target()
        );
        assert_eq!(
            plan.download_url().map(|url| url.starts_with("https://")),
            Some(true)
        );

        // A current/newer version yields no download even when the manifest is valid.
        let current =
            UpdatePlan::resolve("2.0.0-rune.1", ReleaseSource::Cdn, &manifest).expect("plan");
        assert!(!current.available);
        assert!(current.download_url().is_none());
    }

    #[test]
    fn update_plan_resolves_every_selected_mirror() {
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![asset("windows-x86_64")],
        };
        let expected = [
            (ReleaseSource::Github, "github.com/muutot/Clipboard"),
            (ReleaseSource::Gitcode, "gitcode.com/m2u/Clipboard"),
            (ReleaseSource::Cdn, "cdn.clipboard.example.com"),
        ];
        for (source, host) in expected {
            let plan = UpdatePlan::resolve("1.8.6", source, &manifest).expect("plan");
            assert_eq!(plan.source, source);
            assert!(
                plan.manifest_url.contains(host),
                "{host} missing from {}",
                plan.manifest_url
            );
            assert!(plan.manifest_url.contains("v2.0.0-rune.1/latest.json"));
        }
    }

    #[test]
    fn update_plan_never_offers_another_platforms_asset() {
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![asset("windows-x86_64")],
        };
        if crate::platform::current_release_target() != Some("windows-x86_64") {
            let plan =
                UpdatePlan::resolve("1.8.6", ReleaseSource::Gitcode, &manifest).expect("plan");
            assert!(plan.available, "an update exists");
            assert!(
                plan.asset.is_none(),
                "no cross-platform installer is offered"
            );
            assert!(plan.download_url().is_none());
        }
    }

    #[test]
    fn invalid_version_is_an_error() {
        assert!(matches!(
            is_newer("not-a-version", "2.0.0"),
            Err(UpdateError::InvalidVersion(_))
        ));
    }

    #[test]
    fn validates_a_well_formed_manifest() {
        let manifest = Manifest {
            version: "2.0.0".into(),
            prerelease: false,
            notes: "first stable".into(),
            assets: vec![asset("windows-x86_64")],
        };
        manifest.validate().expect("valid");
        assert_eq!(
            manifest.asset_for("windows-x86_64").map(|a| a.size_bytes),
            Some(1024)
        );
        assert!(manifest.asset_for("macos-aarch64").is_none());
    }

    #[test]
    fn rejects_insecure_urls_bad_hashes_and_duplicate_targets() {
        let mut bad = asset("windows-x86_64");
        bad.url = "http://example.com/x.exe".into();
        let manifest = Manifest {
            version: "2.0.0".into(),
            prerelease: false,
            notes: String::new(),
            assets: vec![bad],
        };
        assert!(matches!(
            manifest.validate(),
            Err(UpdateError::InsecureUrl(_))
        ));

        let mut bad = asset("windows-x86_64");
        bad.sha256 = "xyz".into();
        let manifest = Manifest {
            version: "2.0.0".into(),
            prerelease: false,
            notes: String::new(),
            assets: vec![bad],
        };
        assert!(matches!(
            manifest.validate(),
            Err(UpdateError::InvalidSha256(_))
        ));

        let manifest = Manifest {
            version: "2.0.0".into(),
            prerelease: false,
            notes: String::new(),
            assets: vec![asset("windows-x86_64"), asset("windows-x86_64")],
        };
        assert!(matches!(
            manifest.validate(),
            Err(UpdateError::DuplicateTarget(_))
        ));
    }

    #[test]
    fn python_generated_manifest_satisfies_the_rust_contract() {
        // The release workflow generates latest.json with scripts/make_manifest.py (Python);
        // the client validates it here (Rust). A checked-in sample proves the two agree.
        let bytes = include_bytes!("../../../assets/sample-latest.json");
        let manifest = Manifest::load_from_bytes(bytes).expect("python manifest is valid");
        assert_eq!(manifest.version, "2.0.0-rune.1");
        assert!(manifest.prerelease);
        assert_eq!(manifest.assets.len(), 1);
        let asset = manifest.asset_for("windows-x86_64").expect("asset");
        assert!(asset.url.starts_with("https://"));
        assert_eq!(asset.sha256.len(), 64);
    }

    #[test]
    fn asset_verification_accepts_exact_bytes_and_rejects_tampering() {
        use sha2::{Digest, Sha256};
        let bytes = b"rune preview installer payload";
        let digest = hex_encode(Sha256::digest(bytes));
        let mut manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![Asset {
                target: "windows-x86_64".into(),
                url: "https://example.com/a.zip".into(),
                sha256: digest,
                size_bytes: bytes.len() as u64,
            }],
        };
        assert!(manifest.verify_asset("windows-x86_64", bytes).is_ok());
        assert!(
            manifest.verify_asset("linux-x86_64", bytes).is_err(),
            "unknown target"
        );
        assert!(
            manifest
                .verify_asset("windows-x86_64", b"truncated")
                .is_err(),
            "size mismatch is rejected before hashing"
        );

        manifest.assets[0].size_bytes = bytes.len() as u64;
        manifest.assets[0].sha256 = "0".repeat(64);
        assert!(
            manifest.verify_asset("windows-x86_64", bytes).is_err(),
            "digest mismatch blocks the installer"
        );
    }

    #[test]
    fn uppercase_sha256_passes_validation_and_verification() {
        use sha2::{Digest, Sha256};
        let bytes = b"rune preview installer payload";
        let digest = hex_encode(Sha256::digest(bytes));
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![Asset {
                target: "windows-x86_64".into(),
                url: "https://example.com/a.zip".into(),
                sha256: digest.to_ascii_uppercase(),
                size_bytes: bytes.len() as u64,
            }],
        };
        // validate() deliberately accepts any ASCII hex (upper or lower case) ...
        manifest.validate().expect("uppercase hex is valid");
        // ... and verify_asset must not reject a digest that differs only in case.
        assert!(
            manifest.verify_asset("windows-x86_64", bytes).is_ok(),
            "uppercase sha256 digest must still verify"
        );
    }

    #[test]
    fn verify_current_asset_accepts_exact_bytes_and_rejects_tampering() {
        use sha2::{Digest, Sha256};
        let Some(target) = crate::platform::current_release_target() else {
            // Unsupported (OS, arch) combination: current_release_target() returns None and
            // verify_current_asset() has nothing to verify. This host cannot exercise that path.
            return;
        };
        let bytes = b"current platform installer payload";
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![Asset {
                target: target.into(),
                url: format!("https://example.com/{target}.zip"),
                sha256: hex_encode(Sha256::digest(bytes)),
                size_bytes: bytes.len() as u64,
            }],
        };
        assert!(manifest.verify_current_asset(bytes).is_ok());
        let mut tampered = bytes.to_vec();
        tampered[0] ^= 0x01;
        assert_eq!(
            tampered.len(),
            bytes.len(),
            "keep size fixed to isolate digest"
        );
        assert!(
            manifest.verify_current_asset(&tampered).is_err(),
            "tampered bytes must fail digest verification"
        );
    }

    #[test]
    fn streaming_verifier_matches_whole_buffer_verification() {
        use sha2::{Digest, Sha256};
        let payload: Vec<u8> = (0..5000u32).map(|value| (value % 251) as u8).collect();
        let digest = hex_encode(Sha256::digest(&payload));
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![Asset {
                target: "windows-x86_64".into(),
                url: "https://example.com/a.zip".into(),
                sha256: digest,
                size_bytes: payload.len() as u64,
            }],
        };

        // Feed in uneven chunks, as a network download would.
        let mut verifier = manifest
            .stream_verifier("windows-x86_64")
            .expect("verifier");
        for chunk in payload.chunks(713) {
            verifier.push(chunk).expect("chunk");
        }
        assert!(verifier.finish().is_ok(), "streamed digest and size match");

        // Truncation fails on size even if the digest prefix would be identical.
        let mut short = manifest
            .stream_verifier("windows-x86_64")
            .expect("verifier");
        short.push(&payload[..100]).expect("chunk");
        assert!(short.finish().is_err(), "short download is rejected");

        // Overshoot fails as soon as the byte count exceeds the declared size.
        let mut long = manifest
            .stream_verifier("windows-x86_64")
            .expect("verifier");
        long.push(&payload).expect("chunk");
        assert!(
            long.push(b"extra").is_err(),
            "oversized download is rejected early"
        );
    }

    #[test]
    fn a_rejected_push_poisons_the_verifier() {
        use sha2::{Digest, Sha256};
        let payload: Vec<u8> = (0..5000u32).map(|value| (value % 251) as u8).collect();
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![Asset {
                target: "windows-x86_64".into(),
                url: "https://example.com/a.zip".into(),
                sha256: hex_encode(Sha256::digest(&payload)),
                size_bytes: payload.len() as u64,
            }],
        };
        let mut verifier = manifest
            .stream_verifier("windows-x86_64")
            .expect("verifier");

        // The caller first feeds one byte too many, swallows the Err, then removes the extra byte
        // from the next chunk so seen and the hasher would otherwise end up exactly right. Without
        // poisoning, finish() would pass; the verifier must stay failed closed.
        let mut oversized = payload.clone();
        oversized.push(0xff);
        assert!(
            verifier.push(&oversized).is_err(),
            "one byte over the declared size is rejected"
        );
        for chunk in payload.chunks(713) {
            verifier.push(chunk).expect("chunk");
        }
        assert!(
            verifier.finish().is_err(),
            "a verifier that rejected a chunk can never finish cleanly"
        );
    }

    #[test]
    fn streaming_verifier_accepts_uppercase_sha256() {
        use sha2::{Digest, Sha256};
        let payload: Vec<u8> = (0..5000u32).map(|value| (value % 251) as u8).collect();
        let digest = hex_encode(Sha256::digest(&payload));
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: String::new(),
            assets: vec![Asset {
                target: "windows-x86_64".into(),
                url: "https://example.com/a.zip".into(),
                sha256: digest.to_ascii_uppercase(),
                size_bytes: payload.len() as u64,
            }],
        };
        manifest.validate().expect("uppercase hex is valid");
        let mut verifier = manifest
            .stream_verifier("windows-x86_64")
            .expect("verifier");
        for chunk in payload.chunks(713) {
            verifier.push(chunk).expect("chunk");
        }
        assert!(
            verifier.finish().is_ok(),
            "uppercase sha256 digest must pass streaming verification"
        );
    }

    #[test]
    fn hex_encoder_is_lowercase_and_padded() {
        assert_eq!(hex_encode([0x00, 0x0f, 0xff]), "000fff");
    }

    #[test]
    fn generated_manifest_bytes_round_trip_and_validate() {
        let manifest = Manifest {
            version: "2.0.0-rune.1".into(),
            prerelease: true,
            notes: "preview build".into(),
            assets: vec![asset("windows-x86_64")],
        };
        let bytes = manifest.to_json_pretty().expect("valid manifest");
        let loaded = Manifest::load_from_bytes(&bytes).expect("round trip");
        assert_eq!(loaded, manifest);
        assert!(loaded.prerelease);
    }

    #[test]
    fn all_three_channels_publish_the_same_manifest_path() {
        let urls = manifest_urls("2.0.0");
        assert_eq!(urls.len(), 3);
        for source in ReleaseSource::all() {
            let url = urls.get(&source).expect("channel");
            assert!(url.contains("v2.0.0/latest.json"), "{url}");
            assert!(url.starts_with("https://"), "{url}");
        }
    }
}
