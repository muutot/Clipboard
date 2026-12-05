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
    Io(String),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidVersion(value) => write!(f, "invalid version: {value}"),
            Self::InvalidSha256(value) => write!(f, "invalid sha256 for {value}"),
            Self::DuplicateTarget(target) => write!(f, "duplicate asset target: {target}"),
            Self::InsecureUrl(url) => write!(f, "asset URL must be https: {url}"),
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

/// True when `latest` is strictly newer than `current`. Preview versions (`2.0.0-rune.N`) sort
/// below the matching stable release, so a preview never offers a downgrade to its own channel.
pub fn is_newer(current: &str, latest: &str) -> Result<bool, UpdateError> {
    let current =
        semver::Version::parse(current).map_err(|_| UpdateError::InvalidVersion(current.into()))?;
    let latest =
        semver::Version::parse(latest).map_err(|_| UpdateError::InvalidVersion(latest.into()))?;
    Ok(latest > current)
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
