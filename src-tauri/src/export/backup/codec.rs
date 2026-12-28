//! Bounded CLIPENC2 stream codec for encrypted portable backups.
//!
//! Wire grammar is frozen in `docs/ENCRYPTED_BACKUP_DESIGN.md`. A 49-byte
//! authenticated header is followed by length-prefixed AES-256-GCM frames;
//! every frame index is bound into its nonce and AAD. The decoder validates
//! type, ordering, counters, resource hashes and final EOF before a caller may
//! act on the stream.
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use hmac::Hmac;
use rand::TryRng;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{self, Read, Write},
};
use zeroize::Zeroizing;

pub(super) const MAGIC: &[u8; 8] = b"CLIPENC2";
pub(super) const VERSION: u8 = 2;
pub(super) const HEADER_LEN: usize = 49;
pub(super) const MAX_CHUNK: usize = 1024 * 1024;
pub(super) const MAX_FRAME_PLAINTEXT: usize = MAX_CHUNK + 1;
pub(super) const MAX_FRAMES: u32 = 4_000_000;
pub(super) const MAX_PASSWORD_BYTES: usize = 1024;
pub(super) const ITERATIONS: u32 = 600_000;
pub(super) const MAX_RECORD_BYTES: u64 = 512 * 1024 * 1024;
pub(super) const MAX_RESOURCE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub(super) const MAX_RESOURCE_TOTAL_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub(super) const MAX_RESOURCES: u64 = 1_000_000;
pub(super) const AUTH_FAILED: &str = "wrong password or damaged backup";

const RECORD: u8 = 1;
const RESOURCE_START: u8 = 2;
const RESOURCE_DATA: u8 = 3;
const RESOURCE_END: u8 = 4;
const FINAL: u8 = 5;
const EXTENSION_MAX: usize = 16;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, AUTH_FAILED)
}

fn cipher(password: &str, header: &[u8; HEADER_LEN]) -> io::Result<Aes256Gcm> {
    if password.is_empty()
        || password.len() > MAX_PASSWORD_BYTES
        || &header[..8] != MAGIC
        || header[8] != VERSION
    {
        return Err(invalid());
    }
    let mut salt = b"clipboard-portable-backup-v2\0".to_vec();
    salt.extend_from_slice(&header[9..41]);
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2::<Hmac<Sha256>>(password.as_bytes(), &salt, ITERATIONS, key.as_mut())
        .map_err(|_| invalid())?;
    Ok(Aes256Gcm::new((&*key).into()))
}

fn nonce(header: &[u8; HEADER_LEN], index: u32) -> [u8; 12] {
    let mut value = [0u8; 12];
    value[..8].copy_from_slice(&header[41..]);
    value[8..].copy_from_slice(&index.to_be_bytes());
    value
}

fn aad(header: &[u8; HEADER_LEN], index: u32, size: u32) -> Vec<u8> {
    let mut value = header.to_vec();
    value.extend_from_slice(&index.to_be_bytes());
    value.extend_from_slice(&size.to_be_bytes());
    value
}

fn safe_extension(extension: &str) -> bool {
    !extension.is_empty()
        && extension.len() <= EXTENSION_MAX
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

pub(super) struct Encoder<W> {
    writer: W,
    header: [u8; HEADER_LEN],
    cipher: Aes256Gcm,
    index: u32,
    record_bytes: u64,
    resource_bytes: u64,
    resources: HashSet<u32>,
    current: Option<Resource>,
    failed: bool,
    finished: bool,
}

struct Resource {
    declared: u64,
    bytes: u64,
    hash: Sha256,
}

impl<W: Write> Encoder<W> {
    pub(super) fn new(mut writer: W, password: &str) -> io::Result<Self> {
        let mut header = [0u8; HEADER_LEN];
        header[..8].copy_from_slice(MAGIC);
        header[8] = VERSION;
        rand::rngs::SysRng
            .try_fill_bytes(&mut header[9..])
            .map_err(|_| io::Error::other("secure random generation failed"))?;
        let cipher = cipher(password, &header)?;
        writer.write_all(&header)?;
        Ok(Self {
            writer,
            header,
            cipher,
            index: 0,
            record_bytes: 0,
            resource_bytes: 0,
            resources: HashSet::new(),
            current: None,
            failed: false,
            finished: false,
        })
    }

    /// Any encryption or write failure poisons the encoder, preventing nonce reuse.
    fn write_frame(&mut self, plaintext: &[u8]) -> io::Result<()> {
        if self.failed
            || self.finished
            || self.index >= MAX_FRAMES
            || plaintext.is_empty()
            || plaintext.len() > MAX_FRAME_PLAINTEXT
        {
            self.failed = true;
            return Err(invalid());
        }
        self.failed = true;
        let size = u32::try_from(plaintext.len()).map_err(|_| invalid())?;
        let ciphertext = self
            .cipher
            .encrypt(
                &Nonce::from(nonce(&self.header, self.index)),
                Payload {
                    msg: plaintext,
                    aad: &aad(&self.header, self.index, size),
                },
            )
            .map_err(|_| invalid())?;
        self.writer.write_all(&size.to_be_bytes())?;
        self.writer.write_all(&ciphertext)?;
        self.index += 1;
        self.failed = false;
        Ok(())
    }

    pub(super) fn record_chunk(&mut self, data: &[u8]) -> io::Result<()> {
        if data.is_empty()
            || data.len() > MAX_CHUNK
            || self.current.is_some()
            || self.record_bytes + data.len() as u64 > MAX_RECORD_BYTES
        {
            self.failed = true;
            return Err(invalid());
        }
        let mut payload = Zeroizing::new(Vec::with_capacity(data.len() + 1));
        payload.push(RECORD);
        payload.extend_from_slice(data);
        self.write_frame(&payload)?;
        self.record_bytes += data.len() as u64;
        Ok(())
    }

    pub(super) fn resource_start(&mut self, id: u32, size: u64, extension: &str) -> io::Result<()> {
        if self.failed
            || self.finished
            || self.current.is_some()
            || id == 0
            || self.resources.contains(&id)
            || self.resources.len() as u64 >= MAX_RESOURCES
            || size > MAX_RESOURCE_BYTES
            || !safe_extension(extension)
        {
            self.failed = true;
            return Err(invalid());
        }
        let mut payload = Zeroizing::new(Vec::with_capacity(14 + extension.len()));
        payload.push(RESOURCE_START);
        payload.extend_from_slice(&id.to_be_bytes());
        payload.extend_from_slice(&size.to_be_bytes());
        payload.push(extension.len() as u8);
        payload.extend_from_slice(extension.as_bytes());
        self.write_frame(&payload)?;
        self.resources.insert(id);
        self.current = Some(Resource {
            declared: size,
            bytes: 0,
            hash: Sha256::new(),
        });
        Ok(())
    }

    pub(super) fn resource_data(&mut self, data: &[u8]) -> io::Result<()> {
        let Some(current) = self.current.as_ref() else {
            self.failed = true;
            return Err(invalid());
        };
        if data.is_empty()
            || data.len() > MAX_CHUNK
            || current.bytes + data.len() as u64 > current.declared
            || self.resource_bytes + data.len() as u64 > MAX_RESOURCE_TOTAL_BYTES
        {
            self.failed = true;
            return Err(invalid());
        }
        let mut payload = Zeroizing::new(Vec::with_capacity(data.len() + 1));
        payload.push(RESOURCE_DATA);
        payload.extend_from_slice(data);
        self.write_frame(&payload)?;
        let current = self.current.as_mut().ok_or_else(invalid)?;
        current.bytes += data.len() as u64;
        current.hash.update(data);
        self.resource_bytes += data.len() as u64;
        Ok(())
    }

    pub(super) fn resource_end(&mut self) -> io::Result<()> {
        if self.failed || self.finished {
            self.failed = true;
            return Err(invalid());
        }
        let Some(current) = self.current.as_ref() else {
            self.failed = true;
            return Err(invalid());
        };
        let digest = current.hash.clone().finalize();
        let mut payload = Zeroizing::new(Vec::with_capacity(41));
        payload.push(RESOURCE_END);
        payload.extend_from_slice(&current.bytes.to_be_bytes());
        payload.extend_from_slice(&digest);
        self.write_frame(&payload)?;
        self.current = None;
        Ok(())
    }

    pub(super) fn finish(mut self, record_count: u64) -> io::Result<W> {
        if self.failed || self.finished || self.current.is_some() {
            self.failed = true;
            return Err(invalid());
        }
        let mut payload = Zeroizing::new(Vec::with_capacity(33));
        payload.push(FINAL);
        payload.extend_from_slice(&record_count.to_be_bytes());
        payload.extend_from_slice(&(self.resources.len() as u64).to_be_bytes());
        payload.extend_from_slice(&self.record_bytes.to_be_bytes());
        payload.extend_from_slice(&self.resource_bytes.to_be_bytes());
        self.write_frame(&payload)?;
        self.finished = true;
        self.writer.flush()?;
        Ok(self.writer)
    }
}

pub(super) enum Frame {
    Record {
        data: Zeroizing<Vec<u8>>,
    },
    ResourceStart {
        id: u32,
        size: u64,
        extension: String,
    },
    ResourceData {
        data: Zeroizing<Vec<u8>>,
    },
    ResourceEnd {
        bytes: u64,
        sha256: [u8; 32],
    },
    Final {
        record_count: u64,
        resource_count: u64,
        record_bytes: u64,
        resource_bytes: u64,
    },
}

pub(super) struct Decoder<R> {
    reader: R,
    header: [u8; HEADER_LEN],
    cipher: Aes256Gcm,
    index: u32,
    record_bytes: u64,
    resource_bytes: u64,
    resource_count: u64,
    current: Option<Resource>,
    seen: HashSet<u32>,
    finished: bool,
    failed: bool,
}

impl<R: Read> Decoder<R> {
    pub(super) fn new(mut reader: R, password: &str) -> io::Result<Self> {
        let mut header = [0u8; HEADER_LEN];
        reader.read_exact(&mut header).map_err(|_| invalid())?;
        let cipher = cipher(password, &header)?;
        Ok(Self {
            reader,
            header,
            cipher,
            index: 0,
            record_bytes: 0,
            resource_bytes: 0,
            resource_count: 0,
            current: None,
            seen: HashSet::new(),
            finished: false,
            failed: false,
        })
    }

    fn read_next(&mut self) -> io::Result<Option<Frame>> {
        if self.index >= MAX_FRAMES {
            return Err(invalid());
        }
        let mut length = [0u8; 4];
        self.reader.read_exact(&mut length).map_err(|_| invalid())?;
        let size = u32::from_be_bytes(length);
        if size == 0 || size as usize > MAX_FRAME_PLAINTEXT {
            return Err(invalid());
        }
        let mut ciphertext = vec![0u8; size as usize + 16];
        self.reader
            .read_exact(&mut ciphertext)
            .map_err(|_| invalid())?;
        let mut plaintext = Zeroizing::new(
            self.cipher
                .decrypt(
                    &Nonce::from(nonce(&self.header, self.index)),
                    Payload {
                        msg: &ciphertext,
                        aad: &aad(&self.header, self.index, size),
                    },
                )
                .map_err(|_| invalid())?,
        );
        if plaintext.len() != size as usize {
            return Err(invalid());
        }
        let frame = match plaintext[0] {
            RECORD => {
                if self.current.is_some() || plaintext.len() == 1 {
                    return Err(invalid());
                }
                let count = (plaintext.len() - 1) as u64;
                if self.record_bytes + count > MAX_RECORD_BYTES {
                    return Err(invalid());
                }
                self.record_bytes += count;
                plaintext.remove(0);
                Frame::Record { data: plaintext }
            }
            RESOURCE_START => {
                if self.current.is_some()
                    || plaintext.len() < 14
                    || self.resource_count + 1 > MAX_RESOURCES
                    || self.seen.len() as u64 >= MAX_RESOURCES
                {
                    return Err(invalid());
                }
                let id = u32::from_be_bytes(plaintext[1..5].try_into().map_err(|_| invalid())?);
                let size = u64::from_be_bytes(plaintext[5..13].try_into().map_err(|_| invalid())?);
                let ext_len = plaintext[13] as usize;
                if id == 0
                    || size > MAX_RESOURCE_BYTES
                    || ext_len == 0
                    || ext_len > EXTENSION_MAX
                    || plaintext.len() != 14 + ext_len
                {
                    return Err(invalid());
                }
                let extension = std::str::from_utf8(&plaintext[14..]).map_err(|_| invalid())?;
                if !safe_extension(extension) || self.seen.contains(&id) {
                    return Err(invalid());
                }
                self.seen.insert(id);
                let extension = extension.to_owned();
                self.current = Some(Resource {
                    declared: size,
                    bytes: 0,
                    hash: Sha256::new(),
                });
                Frame::ResourceStart {
                    id,
                    size,
                    extension,
                }
            }
            RESOURCE_DATA => {
                let Some(current) = self.current.as_mut() else {
                    return Err(invalid());
                };
                if plaintext.len() == 1 {
                    return Err(invalid());
                }
                let count = (plaintext.len() - 1) as u64;
                if current.bytes + count > current.declared
                    || self.resource_bytes + count > MAX_RESOURCE_TOTAL_BYTES
                {
                    return Err(invalid());
                }
                current.bytes += count;
                current.hash.update(&plaintext[1..]);
                self.resource_bytes += count;
                plaintext.remove(0);
                Frame::ResourceData { data: plaintext }
            }
            RESOURCE_END => {
                let Some(current) = self.current.as_ref() else {
                    return Err(invalid());
                };
                if plaintext.len() != 41 {
                    return Err(invalid());
                }
                let bytes = u64::from_be_bytes(plaintext[1..9].try_into().map_err(|_| invalid())?);
                let digest = current.hash.clone().finalize();
                if bytes != current.bytes || plaintext[9..] != digest[..] {
                    return Err(invalid());
                }
                self.current = None;
                self.resource_count += 1;
                Frame::ResourceEnd {
                    bytes,
                    sha256: plaintext[9..].try_into().map_err(|_| invalid())?,
                }
            }
            FINAL => {
                if self.current.is_some() || plaintext.len() != 33 {
                    return Err(invalid());
                }
                let record_count =
                    u64::from_be_bytes(plaintext[1..9].try_into().map_err(|_| invalid())?);
                let resource_count =
                    u64::from_be_bytes(plaintext[9..17].try_into().map_err(|_| invalid())?);
                let record_bytes =
                    u64::from_be_bytes(plaintext[17..25].try_into().map_err(|_| invalid())?);
                let resource_bytes =
                    u64::from_be_bytes(plaintext[25..33].try_into().map_err(|_| invalid())?);
                if resource_count != self.resource_count
                    || record_bytes != self.record_bytes
                    || resource_bytes != self.resource_bytes
                {
                    return Err(invalid());
                }
                let mut tail = [0u8; 1];
                if self.reader.read(&mut tail).map_err(|_| invalid())? != 0 {
                    return Err(invalid());
                }
                self.finished = true;
                Frame::Final {
                    record_count,
                    resource_count,
                    record_bytes,
                    resource_bytes,
                }
            }
            _ => return Err(invalid()),
        };
        self.index = self.index.checked_add(1).ok_or_else(invalid)?;
        Ok(Some(frame))
    }

    pub(super) fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        if self.failed {
            return Err(invalid());
        }
        if self.finished {
            return Ok(None);
        }
        let result = self.read_next();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "synthetic strong backup password";

    fn encode_records_and_resources(
        records: &[&[u8]],
        resources: &[(u32, &str, &[u8])],
    ) -> Vec<u8> {
        let mut encoder = Encoder::new(Vec::new(), PASSWORD).unwrap();
        for (id, extension, data) in resources {
            encoder
                .resource_start(*id, data.len() as u64, extension)
                .unwrap();
            for chunk in data.chunks(MAX_CHUNK) {
                encoder.resource_data(chunk).unwrap();
            }
            encoder.resource_end().unwrap();
        }
        for record in records {
            for chunk in record.chunks(MAX_CHUNK) {
                encoder.record_chunk(chunk).unwrap();
            }
        }
        encoder.finish(records.len() as u64).unwrap()
    }

    type DecodedPayload = (Vec<Vec<u8>>, Vec<Vec<u8>>);

    fn decode_all(bytes: &[u8], password: &str) -> io::Result<DecodedPayload> {
        let mut decoder = Decoder::new(bytes, password)?;
        let mut records = Vec::new();
        let mut resources = Vec::new();
        let mut current: Option<Vec<u8>> = None;
        let mut saw_final = false;
        while let Some(frame) = decoder.next_frame()? {
            if saw_final {
                return Err(invalid());
            }
            match frame {
                Frame::Record { data } => records.push(data.to_vec()),
                Frame::ResourceStart { .. } => current = Some(Vec::new()),
                Frame::ResourceData { data } => current
                    .as_mut()
                    .ok_or_else(invalid)?
                    .extend_from_slice(&data),
                Frame::ResourceEnd { .. } => {
                    resources.push(current.take().ok_or_else(invalid)?);
                }
                Frame::Final {
                    record_count,
                    resource_count,
                    ..
                } => {
                    if record_count != records.len() as u64
                        || resource_count != resources.len() as u64
                    {
                        return Err(invalid());
                    }
                    saw_final = true;
                }
            }
        }
        if !saw_final {
            return Err(invalid());
        }
        Ok((records, resources))
    }

    fn frame_spans(bytes: &[u8]) -> Vec<(usize, usize)> {
        let mut spans = Vec::new();
        let mut offset = HEADER_LEN;
        while offset < bytes.len() {
            let size = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
            let end = offset + 4 + size + 16;
            spans.push((offset, end));
            offset = end;
        }
        assert_eq!(offset, bytes.len());
        spans
    }

    fn raw_stream(payloads: &[Vec<u8>]) -> Vec<u8> {
        let mut header = [0u8; HEADER_LEN];
        header[..8].copy_from_slice(MAGIC);
        header[8] = VERSION;
        let mut salt = [0u8; 40];
        for (index, byte) in salt.iter_mut().enumerate() {
            *byte = index as u8;
        }
        header[9..].copy_from_slice(&salt);
        let cipher = cipher(PASSWORD, &header).unwrap();
        let mut bytes = header.to_vec();
        for (index, payload) in payloads.iter().enumerate() {
            let size = payload.len() as u32;
            let ciphertext = cipher
                .encrypt(
                    &Nonce::from(nonce(&header, index as u32)),
                    Payload {
                        msg: payload,
                        aad: &aad(&header, index as u32, size),
                    },
                )
                .unwrap();
            bytes.extend_from_slice(&size.to_be_bytes());
            bytes.extend_from_slice(&ciphertext);
        }
        bytes
    }

    fn final_payload(
        record_count: u64,
        resource_count: u64,
        record_bytes: u64,
        resource_bytes: u64,
    ) -> Vec<u8> {
        let mut payload = vec![FINAL];
        payload.extend_from_slice(&record_count.to_be_bytes());
        payload.extend_from_slice(&resource_count.to_be_bytes());
        payload.extend_from_slice(&record_bytes.to_be_bytes());
        payload.extend_from_slice(&resource_bytes.to_be_bytes());
        payload
    }

    #[test]
    fn format_header_chunk_boundaries_and_empty_stream_roundtrip() {
        let encoded = encode_records_and_resources(&[], &[]);
        assert_eq!(&encoded[..8], MAGIC);
        assert_eq!(encoded[8], VERSION);
        assert_eq!(encoded.len(), HEADER_LEN + 4 + 33 + 16);
        assert_eq!(decode_all(&encoded, PASSWORD).unwrap(), (vec![], vec![]));

        let boundary = vec![b'x'; MAX_CHUNK];
        let encoded = encode_records_and_resources(
            &[b"record one", b"record two"],
            &[
                (1, "png", &boundary),
                (7, "bin", &[]),
                (9, "txt", &vec![b'y'; MAX_CHUNK + 1]),
            ],
        );
        let (records, resources) = decode_all(&encoded, PASSWORD).unwrap();
        assert_eq!(
            records,
            vec![b"record one".to_vec(), b"record two".to_vec()]
        );
        assert_eq!(resources[0], boundary);
        assert_eq!(resources[1], Vec::<u8>::new());
        assert_eq!(resources[2], vec![b'y'; MAX_CHUNK + 1]);
        assert!(!encoded.windows(14).any(|window| window == b"synthetic str"));
        assert!(!encoded.windows(9).any(|window| window == b"record tw"));
        let spans = frame_spans(&encoded);
        assert_eq!(spans.len(), 2 + 3 + 2 + 4 + 1);

        // A second export uses fresh salt and nonce prefix.
        let again = encode_records_and_resources(&[], &[]);
        assert_ne!(&encoded[9..HEADER_LEN], &again[9..HEADER_LEN]);
    }

    #[test]
    fn authentication_rejects_wrong_password_tampering_truncation_and_append() {
        let encoded = encode_records_and_resources(&[b"first record"], &[(3, "bin", b"payload")]);
        assert_eq!(
            decode_all(&encoded, "wrong synthetic password")
                .unwrap_err()
                .to_string(),
            AUTH_FAILED
        );
        for index in [
            0,
            7,
            8,
            9,
            40,
            41,
            48,
            HEADER_LEN,
            HEADER_LEN + 4,
            encoded.len() - 1,
        ] {
            let mut damaged = encoded.clone();
            damaged[index] ^= 1;
            assert!(decode_all(&damaged, PASSWORD).is_err(), "byte {index}");
        }
        for length in [
            0,
            1,
            HEADER_LEN - 1,
            HEADER_LEN,
            encoded.len() - 1,
            HEADER_LEN + 10,
        ] {
            assert!(decode_all(&encoded[..length], PASSWORD).is_err());
        }
        let mut appended = encoded;
        appended.push(0);
        assert!(decode_all(&appended, PASSWORD).is_err());
    }

    #[test]
    fn decoder_rejects_reordering_duplication_and_missing_final_or_end() {
        let encoded = encode_records_and_resources(&[b"one", b"two"], &[]);
        let spans = frame_spans(&encoded);
        assert_eq!(spans.len(), 3);
        let first = &encoded[spans[0].0..spans[0].1];
        let second = &encoded[spans[1].0..spans[1].1];
        let mut reordered = encoded[..HEADER_LEN].to_vec();
        reordered.extend_from_slice(second);
        reordered.extend_from_slice(first);
        reordered.extend_from_slice(&encoded[spans[2].0..]);
        assert!(decode_all(&reordered, PASSWORD).is_err());
        let mut duplicated = encoded[..spans[1].0].to_vec();
        duplicated.extend_from_slice(second);
        duplicated.extend_from_slice(&encoded[spans[1].0..]);
        assert!(decode_all(&duplicated, PASSWORD).is_err());
        assert!(decode_all(&encoded[..spans[2].0], PASSWORD).is_err());
        assert!(decode_all(&encoded[..spans[1].1], PASSWORD).is_err());

        let encoded = encode_records_and_resources(&[], &[(1, "bin", b"payload")]);
        let spans = frame_spans(&encoded);
        assert_eq!(spans.len(), 4);
        // A stream ending after resource data without ResourceEnd or Final fails.
        assert!(decode_all(&encoded[..spans[1].1], PASSWORD).is_err());
        // ResourceEnd followed by no Final still fails.
        assert!(decode_all(&encoded[..spans[3].0], PASSWORD).is_err());
    }

    #[test]
    fn frame_grammar_rejects_bad_order_types_ids_and_counters() {
        // A final frame alone is valid when all counters are zero.
        assert!(decode_all(&raw_stream(&[final_payload(0, 0, 0, 0)]), PASSWORD).is_ok());
        // Record frame and final frame with a mismatching record count.
        assert!(
            decode_all(
                &raw_stream(&[vec![RECORD, b'a'], final_payload(2, 0, 1, 0)]),
                PASSWORD
            )
            .is_err()
        );
        // Resource data without a resource start.
        assert!(decode_all(&raw_stream(&[vec![RESOURCE_DATA, b'x']]), PASSWORD).is_err());
        // Unknown frame types and malformed starts.
        assert!(decode_all(&raw_stream(&[vec![9]]), PASSWORD).is_err());
        assert!(decode_all(&raw_stream(&[vec![RESOURCE_START, 0, 0, 0, 1]]), PASSWORD).is_err());
        // Resource start without end.
        assert!(
            decode_all(
                &raw_stream(&[
                    vec![RESOURCE_START, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, b'a'],
                    final_payload(0, 0, 0, 0)
                ]),
                PASSWORD
            )
            .is_err()
        );
        // Wrong resource end digest and duplicate ids.
        let start = vec![
            RESOURCE_START,
            0,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            1,
            b'a',
        ];
        let mut bad_end = vec![RESOURCE_END];
        bad_end.extend_from_slice(&0u64.to_be_bytes());
        bad_end.extend_from_slice(&[0u8; 32]);
        assert!(
            decode_all(
                &raw_stream(&[start.clone(), bad_end.clone(), final_payload(0, 1, 0, 0)]),
                PASSWORD
            )
            .is_err()
        );
        let digest = Sha256::digest([]);
        let mut good_end = vec![RESOURCE_END];
        good_end.extend_from_slice(&0u64.to_be_bytes());
        good_end.extend_from_slice(&digest);
        assert!(
            decode_all(
                &raw_stream(&[
                    start.clone(),
                    good_end.clone(),
                    start.clone(),
                    good_end,
                    final_payload(0, 2, 0, 0)
                ]),
                PASSWORD
            )
            .is_err()
        );
    }

    #[test]
    fn oversized_length_is_rejected_before_decryption() {
        let encoded = encode_records_and_resources(&[b"x"], &[]);
        let mut damaged = encoded;
        damaged[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode_all(&damaged, PASSWORD).is_err());
    }

    #[test]
    fn encoder_enforces_limits_and_poisons_failed_streams() {
        assert!(Encoder::new(Vec::new(), "").is_err());
        assert!(Encoder::new(Vec::new(), &"p".repeat(MAX_PASSWORD_BYTES + 1)).is_err());

        let mut encoder = Encoder::new(Vec::new(), PASSWORD).unwrap();
        assert!(encoder.record_chunk(&[]).is_err());
        assert!(encoder.finish(0).is_err());

        let mut encoder = Encoder::new(Vec::new(), PASSWORD).unwrap();
        assert!(encoder.record_chunk(&vec![0u8; MAX_CHUNK + 1]).is_err());
        assert!(encoder.finish(0).is_err());

        let mut encoder = Encoder::new(Vec::new(), PASSWORD).unwrap();
        assert!(encoder.resource_start(0, 1, "bin").is_err());
        assert!(encoder.resource_start(1, 1, "../x").is_err());
        assert!(
            encoder
                .resource_start(1, MAX_RESOURCE_BYTES + 1, "bin")
                .is_err()
        );

        let mut encoder = Encoder::new(Vec::new(), PASSWORD).unwrap();
        encoder.resource_start(1, 3, "bin").unwrap();
        assert!(encoder.resource_data(b"four").is_err());
        assert!(encoder.finish(0).is_err());

        let mut encoder = Encoder::new(Vec::new(), PASSWORD).unwrap();
        encoder.resource_start(1, 0, "bin").unwrap();
        encoder.resource_end().unwrap();
        assert!(encoder.resource_start(1, 0, "bin").is_err());
        assert!(encoder.finish(0).is_err());
    }

    #[test]
    fn write_failures_poison_the_encoder_without_nonce_reuse() {
        struct FailingWriter {
            remaining: usize,
        }
        impl Write for FailingWriter {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.remaining == 0 {
                    return Err(io::Error::other("synthetic disk full"));
                }
                let count = bytes.len().min(self.remaining);
                self.remaining -= count;
                Ok(count)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut encoder = Encoder::new(
            FailingWriter {
                remaining: HEADER_LEN + 5,
            },
            PASSWORD,
        )
        .unwrap();
        assert!(encoder.record_chunk(b"content").is_err());
        assert!(encoder.record_chunk(b"retry").is_err());
        assert!(encoder.finish(0).is_err());
    }
}
