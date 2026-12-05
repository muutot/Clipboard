//! Rune sync v1 wire-format **byte-contract skeleton** (zero external dependencies).
//!
//! This module pins the structural half of the published desktop sync-v1 contract so the
//! Rune core can validate shapes without pulling in any crypto/compression crate. It does
//! **not** encrypt, hash, compress, or derive keys. Every function here is pure byte
//! manipulation over `std` only.
//!
//! # Frozen 20-byte header layout
//!
//! Source of truth: `src-tauri/crates/clipboard-sync/src/v1/wire/mod.rs:26-30` and
//! `src-tauri/crates/clipboard-sync/src/v1/wire/crypto.rs:168-176,185-208`.
//!
//! ```text
//! offset  size  field
//! 0       8     MAGIC = b"CLPSYNC1"
//! 8       2     format version (u16, little-endian) = 1
//! 10      1     object kind  (1=device_head 2=snapshot 3=segment
//!                             4=checkpoint  5=checkpoint_head 6=resource)
//! 11      1     flags        (0x01 = encrypted; other bits reserved)
//! 12      8     uncompressed size (u64, little-endian)
//! ```
//!
//! There is **no** `scope_hash` in the published 20-byte header — the scope is bound to
//! the derived key, not embedded here (`dsh/rune-sync-contract.md:44,48`). Do not invent
//! one; it would desynchronise the AAD and break every content-addressed object key.
//!
//! # Deterministic nonce semantics (documented, NOT implemented)
//!
//! The published format derives nonces deterministically so a logical retry reproduces the
//! exact same ciphertext and therefore the same SHA-256 content-addressed object key
//! (`dsh/rune-sync-contract.md:82`, `crypto.rs:254-265`):
//!
//! ```text
//! envelope nonce = SHA256("clipboard-sync-v1-nonce\0" || header || compressed)[..12]
//! envelope aad   = the 20-byte header
//! resource nonce = HMAC-SHA256(key, "clipboard-sync-v1-resource-nonce\0"
//!                              || object_key || chunk_index_le64)[..12]
//! resource aad   = header || 0x00 || object_key || chunk_index_le64
//! resource chunk = fixed 1 MiB plaintext + 16-byte AES-GCM tag
//! ```
//!
//! **Do not "improve" this into a random nonce.** Nothing in this module performs any of
//! the above hashing or encryption — only the layout, the validation rules, and the canonical
//! key spellings live here.
//!
//! # Deliberately unimplemented / undecided
//!
//! - Real `PBKDF2-HMAC-SHA256(310_000)`, `HMAC-SHA256`, `AES-256-GCM`, `zstd(level 3)` and
//!   `bincode` require new direct dependencies in `rune/Cargo.toml`, which is outside this
//!   skeleton's scope. Key derivation, namespace check, envelope/resource crypto and
//!   compression are therefore **not implemented here**.
//! - Whether Rune must interoperate with the published v1 S3 namespace or use an
//!   independent namespace is **still an open decision** (agent-157's hard decision point,
//!   `dsh/rune-sync-contract.md:182,199`). If interop is chosen, every byte rule above is
//!   frozen; if independent, the contract may be simplified. This module currently mirrors
//!   the interop-compatible spelling so no decision is pre-empted.

/// Magic prefix, the first 8 bytes of every envelope header.
pub const SYNC_MAGIC: &[u8; 8] = b"CLPSYNC1";

/// Total header length in bytes.
pub const HEADER_LEN: usize = 20;

/// Version stored in bytes `[8..10]` (little-endian).
pub const FORMAT_VERSION: u16 = 1;

/// Bit in the flags byte (`[11]`) marking an object as AES-GCM encrypted.
pub const FLAG_ENCRYPTED: u8 = 0x01;

/// Mask of all flags understood by the frozen v1 format.
pub const KNOWN_FLAGS: u8 = FLAG_ENCRYPTED;

/// Fixed plaintext chunk size for binary resources (`dsh/rune-sync-contract.md:77`).
pub const RESOURCE_CHUNK_BYTES: usize = 1024 * 1024;

/// Object kind stored in byte `[10]` (frozen in `wire/crypto.rs:5-14`).
pub const KIND_DEVICE_HEAD: u8 = 1;
pub const KIND_SNAPSHOT: u8 = 2;
pub const KIND_SEGMENT: u8 = 3;
pub const KIND_CHECKPOINT: u8 = 4;
pub const KIND_CHECKPOINT_HEAD: u8 = 5;
pub const KIND_RESOURCE: u8 = 6;

/// Width of every fixed-width decimal identifier in object keys
/// (`layout.rs:8`, sequence/generation fields).
pub const KEY_NUMBER_WIDTH: usize = 20;

/// Separator between a base object key and its chunk index in
/// [`chunk_object_key`]. `#` never appears in a canonical v1 object key.
const CHUNK_KEY_SEPARATOR: char = '#';

/// The structural content of a 20-byte sync-v1 header.
///
/// `MAGIC` is implicit: [`encode_header`] always emits [`SYNC_MAGIC`] and
/// [`decode_header`] validates it, so it is not stored as a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncHeader {
    /// Format version at `[8..10]` (little-endian). [`FORMAT_VERSION`] for v1.
    pub version: u16,
    /// Object kind at `[10]`; one of the `KIND_*` constants.
    pub kind: u8,
    /// Flags at `[11]`; only bits in [`KNOWN_FLAGS`] are defined.
    pub flags: u8,
    /// Uncompressed plaintext size at `[12..20]` (little-endian).
    pub uncompressed_size: u64,
}

impl SyncHeader {
    /// Convenience constructor that always uses the frozen v1 version.
    pub fn new(kind: u8, flags: u8, uncompressed_size: u64) -> Self {
        Self {
            version: FORMAT_VERSION,
            kind,
            flags,
            uncompressed_size,
        }
    }

    /// True when the flags bit for authenticated encryption is set.
    pub fn is_encrypted(&self) -> bool {
        self.flags & FLAG_ENCRYPTED != 0
    }
}

/// Why a byte slice is not a valid sync-v1 header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderError {
    /// Fewer than [`HEADER_LEN`] bytes were supplied.
    TooShort { len: usize },
    /// The first 8 bytes are not [`SYNC_MAGIC`].
    BadMagic,
    /// The version at `[8..10]` is not [`FORMAT_VERSION`].
    UnsupportedVersion(u16),
    /// The byte at `[10]` is not one of the `KIND_*` constants.
    UnknownObjectKind(u8),
    /// The byte at `[11]` sets bits outside [`KNOWN_FLAGS`].
    UnknownFlags(u8),
}

impl std::fmt::Display for HeaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort { len } => write!(f, "sync header is {len} bytes, need {HEADER_LEN}"),
            Self::BadMagic => write!(f, "sync header magic does not match"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported sync format version {v}"),
            Self::UnknownObjectKind(k) => write!(f, "unknown sync object kind {k}"),
            Self::UnknownFlags(fl) => write!(f, "sync header has unknown flag bits {fl:#04x}"),
        }
    }
}

impl std::error::Error for HeaderError {}

/// Serializes a header into exactly [`HEADER_LEN`] bytes.
///
/// This is a pure layout write: it does not encrypt, hash, or compress anything.
pub fn encode_header(header: &SyncHeader) -> [u8; HEADER_LEN] {
    let mut bytes = [0u8; HEADER_LEN];
    bytes[..SYNC_MAGIC.len()].copy_from_slice(SYNC_MAGIC);
    bytes[8..10].copy_from_slice(&header.version.to_le_bytes());
    bytes[10] = header.kind;
    bytes[11] = header.flags;
    bytes[12..20].copy_from_slice(&header.uncompressed_size.to_le_bytes());
    bytes
}

/// Parses and validates the first [`HEADER_LEN`] bytes of an envelope.
///
/// Extra trailing bytes (nonce + ciphertext for encrypted objects, or the zstd
/// payload for plaintext ones) are intentionally ignored; they belong to the
/// envelope, not the header.
pub fn decode_header(data: &[u8]) -> Result<SyncHeader, HeaderError> {
    if data.len() < HEADER_LEN {
        return Err(HeaderError::TooShort { len: data.len() });
    }
    if &data[..SYNC_MAGIC.len()] != SYNC_MAGIC {
        return Err(HeaderError::BadMagic);
    }
    let version = u16::from_le_bytes([data[8], data[9]]);
    if version != FORMAT_VERSION {
        return Err(HeaderError::UnsupportedVersion(version));
    }
    let kind = data[10];
    if !matches!(
        kind,
        KIND_DEVICE_HEAD
            | KIND_SNAPSHOT
            | KIND_SEGMENT
            | KIND_CHECKPOINT
            | KIND_CHECKPOINT_HEAD
            | KIND_RESOURCE
    ) {
        return Err(HeaderError::UnknownObjectKind(kind));
    }
    let flags = data[11];
    if flags & !KNOWN_FLAGS != 0 {
        return Err(HeaderError::UnknownFlags(flags));
    }
    let uncompressed_size = u64::from_le_bytes([
        data[12], data[13], data[14], data[15], data[16], data[17], data[18], data[19],
    ]);
    Ok(SyncHeader {
        version,
        kind,
        flags,
        uncompressed_size,
    })
}

/// True when `key` is one of the three canonical identifier spellings used by
/// the v1 object tree (`dsh/rune-sync-contract.md:99`, `layout.rs:58-89`):
///
/// - a 64-character lowercase hexadecimal SHA-256 digest;
/// - a canonical lowercase UUID (`8-4-4-4-12`);
/// - a [`KEY_NUMBER_WIDTH`]-digit decimal (sequence / generation).
///
/// Full path keys such as `v1/heads/{uuid}.bin` are assembled by layout builders
/// and are **not** what this predicate validates; it checks the atomic identifier
/// components only.
pub fn is_valid_object_key(key: &str) -> bool {
    is_lowercase_hex_digest(key) || is_canonical_uuid(key) || is_fixed_width_decimal(key)
}

fn is_lowercase_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_canonical_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, byte) in value.bytes().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_digit() && !matches!(byte, b'a'..=b'f') {
            return false;
        }
    }
    true
}

fn is_fixed_width_decimal(value: &str) -> bool {
    value.len() == KEY_NUMBER_WIDTH && value.bytes().all(|b| b.is_ascii_digit())
}

/// Builds the canonical chunk key for one 1 MiB plaintext chunk of a binary
/// resource.
///
/// Format: `"{object_key}#{chunk_no:020}"` — the base object key verbatim, the
/// [`CHUNK_KEY_SEPARATOR`], then the chunk index as a fixed 20-digit decimal,
/// matching the width convention for sequence/generation fields in the object
/// tree (`dsh/rune-sync-contract.md:99`).
///
/// Note: the published desktop implementation streams these 1 MiB chunks **inside a
/// single encrypted resource object** and does not create one S3 object per chunk
/// (`dsh/rune-sync-contract.md:77-80`). This key spelling is a Rune-side skeleton
/// convention for naming chunks locally; whether it maps to real S3 keys depends on
/// the still-undecided namespace interop choice (see module docs).
pub fn chunk_object_key(object_key: &str, chunk_no: u64) -> String {
    format!(
        "{object_key}{CHUNK_KEY_SEPARATOR}{chunk_no:0width$}",
        width = KEY_NUMBER_WIDTH
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const UUID: &str = "c527a31e-7f42-43cf-bf73-6e5fbed4be18";

    #[test]
    fn header_round_trip_preserves_all_fields() {
        let header = SyncHeader::new(KIND_SEGMENT, FLAG_ENCRYPTED, 1_234_567);
        let bytes = encode_header(&header);
        assert_eq!(&bytes[..8], SYNC_MAGIC);
        assert_eq!(bytes.len(), HEADER_LEN);
        assert_eq!(decode_header(&bytes).unwrap(), header);
    }

    #[test]
    fn header_round_trip_with_large_uncompressed_size() {
        let header = SyncHeader::new(KIND_RESOURCE, 0, u64::MAX);
        let bytes = encode_header(&header);
        assert_eq!(decode_header(&bytes).unwrap(), header);
    }

    #[test]
    fn header_layout_matches_published_byte_offsets() {
        let bytes = encode_header(&SyncHeader::new(KIND_SNAPSHOT, FLAG_ENCRYPTED, 7));
        assert_eq!(&bytes[8..10], &FORMAT_VERSION.to_le_bytes());
        assert_eq!(bytes[10], KIND_SNAPSHOT);
        assert_eq!(bytes[11], FLAG_ENCRYPTED);
        assert_eq!(&bytes[12..20], &7u64.to_le_bytes());
    }

    #[test]
    fn decode_rejects_bad_magic() {
        let mut bytes = encode_header(&SyncHeader::new(KIND_SEGMENT, 0, 0));
        bytes[0] = b'X';
        assert_eq!(decode_header(&bytes), Err(HeaderError::BadMagic));
    }

    #[test]
    fn decode_rejects_unsupported_version() {
        let mut bytes = encode_header(&SyncHeader::new(KIND_SEGMENT, 0, 0));
        bytes[8..10].copy_from_slice(&2u16.to_le_bytes());
        assert_eq!(
            decode_header(&bytes),
            Err(HeaderError::UnsupportedVersion(2))
        );
    }

    #[test]
    fn decode_rejects_short_input() {
        assert_eq!(decode_header(&[]), Err(HeaderError::TooShort { len: 0 }));
        assert_eq!(
            decode_header(&[0u8; 19]),
            Err(HeaderError::TooShort { len: 19 })
        );
    }

    #[test]
    fn decode_rejects_unknown_kind_and_flags() {
        let mut bytes = encode_header(&SyncHeader::new(KIND_SEGMENT, 0, 0));
        bytes[10] = 0;
        assert_eq!(
            decode_header(&bytes),
            Err(HeaderError::UnknownObjectKind(0))
        );

        let mut bytes = encode_header(&SyncHeader::new(KIND_SEGMENT, 0, 0));
        bytes[11] = 0x02;
        assert_eq!(decode_header(&bytes), Err(HeaderError::UnknownFlags(0x02)));
    }

    #[test]
    fn decode_ignores_envelope_payload_bytes() {
        let mut bytes = encode_header(&SyncHeader::new(KIND_RESOURCE, FLAG_ENCRYPTED, 3)).to_vec();
        bytes.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
        let header = decode_header(&bytes).unwrap();
        assert_eq!(header.kind, KIND_RESOURCE);
        assert!(header.is_encrypted());
        assert_eq!(header.uncompressed_size, 3);
    }

    #[test]
    fn is_valid_object_key_accepts_canonical_forms() {
        assert!(is_valid_object_key(DIGEST));
        assert!(is_valid_object_key(UUID));
        assert!(is_valid_object_key("00000000000000000001"));
    }

    #[test]
    fn is_valid_object_key_rejects_noncanonical_and_junk() {
        assert!(!is_valid_object_key(""));
        assert!(!is_valid_object_key(&DIGEST.to_uppercase()));
        assert!(!is_valid_object_key(&DIGEST[..63]));
        assert!(!is_valid_object_key(&UUID.to_uppercase()));
        assert!(!is_valid_object_key("c527a31e-7f42-43cf-bf73-6e5fbed4be1"));
        assert!(!is_valid_object_key("0000000000000000001"));
        assert!(!is_valid_object_key("000000000000000000001"));
        assert!(!is_valid_object_key("not-a-key"));
    }

    #[test]
    fn chunk_object_key_uses_fixed_width_index() {
        let base = format!("v1/resources/image/sha256-{DIGEST}.png");
        assert_eq!(
            chunk_object_key(&base, 0),
            format!("{base}#00000000000000000000")
        );
        assert_eq!(
            chunk_object_key(&base, 123),
            format!("{base}#00000000000000000123")
        );
        assert_eq!(
            chunk_object_key(&base, u64::MAX),
            format!("{base}#18446744073709551615")
        );
    }
}
