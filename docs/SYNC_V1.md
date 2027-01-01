# Sync v1: S3-first replication protocol

Status: first and only supported sync protocol. The implementation may land in small verified
commits, but it must not preserve, read or convert the baseline/oplog wire format.

## Workload and priorities

The protocol is sized for at least three devices, each beginning with roughly 100,000 distinct
clipboard records and adding about 200 records per day.

Priorities, in order:

1. keep normal local capture and reads independent of network latency;
2. minimize local and remote storage amplification;
3. upload and download only new metadata and previously unseen binary resources;
4. avoid remote work proportional to the complete history during an ordinary sync;
5. remain crash-safe and convergent when devices sync concurrently or return after being offline.

Sync latency is not traded for mutable remote log files. Every published data pack is immutable;
the small per-device head is the only routinely overwritten object.

## Runtime entry points

The desktop runtime supports only S3-compatible storage. `get_sync_config`, `set_sync_config`,
typed `test_sync_connection`, `sync_now`, and on-demand `materialize_clipboard_item` are the complete
sync Tauri surface; automatic sync calls the same internal `run_sync_cancellable` function as manual sync. Without an encryption password, runs refuse to upload unless `allow_plaintext_upload` is explicitly enabled in the sync settings; the automatic worker skips due runs until then. Every finished run emits `sync-run-finished` for the settings panel and persists the last-run skipped-resource count. The old remote-backup list/download/verification,
compaction, WebDAV, baseline and oplog IPC surfaces are not registered.

Each run snapshots configuration once, releases the config lock, derives at most one optional
remote-scoped encryption key in the ordinary case, creates one prefix-scoped S3 object store, and enters the v1 engine. Desktop local-only policy gates all entries and cancels active S3 work.
The frontend exposes `segmentMaxEntries` plus image/file resource byte limits; it has no mutable-log
rollover or remote-file-retention settings.

## Remote namespace

All v1 objects live below the configured remote prefix in an isolated `v1/` namespace:

```text
v1/
├─ namespace.json
├─ heads/{device_id}.bin
├─ checkpoint.bin
├─ checkpoints/{generation:020}-{sha256}.pack
├─ snapshots/{device_id}/{epoch}/{sha256}.pack
├─ segments/{device_id}/{epoch}/{first:020}-{last:020}-{sha256}.pack
├─ resource-refs/{generation:020}-{sha256}.json
└─ resources/{image|file|icon}/sha256-{digest}.{ext}
```

`resource-refs/` objects are optional GC manifests written only while the
`manifest` resource-cleanup mode is selected. They list the resource keys
referenced by one checkpoint and are not part of the checkpoint pointer or pack
format; readers that do not know them ignore them.

`namespace.json` version 1 holds a public 64-hex derivation scope and an optional
domain-separated HMAC key check. It contains no login credential, password or AES
key. New namespaces derive their identity from endpoint/region/bucket/prefix,
excluding S3 Access Key and Secret Key. A desktop run reads and verifies this
small binding before entering the engine, even with a warm head cache, so changing
the encryption password/mode cannot publish mixed ciphertext.

Existing v1 namespaces without a descriptor retain their legacy derivation scope:
the first upgraded client must authenticate all existing canonical pointers with
the original S3 Access Key and password, then create the binding with If-None-Match
and read it back. After that, clients with different/rotated S3 credentials discover
the same scope. This does not rewrite packs or move SQLite resource references.
If credentials were already rotated and no client has the old binding, run the
upgrade once with the original Access Key; do not delete the old data. Every active
client should be upgraded before introducing different credentials.

The desktop caches the public binding under `sync_namespace:<stable-scope>` in
SQLite for offline local-resource lookup. A changed remote binding is rejected;
a missing binding may be repaired from that cached identity after authenticating
existing pointers. Cold concurrent creators adopt only a password/mode-compatible
conditional-write winner. Cached copies are not a substitute for the per-run remote
check. Warm desktop runs add one small descriptor GET to the engine-only request
counts documented below; local materialization reads the cache without that GET.

- `device_id` is the persisted UUID belonging to one local database.
- A data-directory migration creates an independent target database with a fresh
  UUID and resets its per-scope publication state for a complete bootstrap. The
  retained source keeps its UUID so a still-running old instance and the target
  cannot overwrite heads or delete segments in one device namespace. Existing row
  versions, pending outbox, cursors and canonical resource references are retained.
  The new identity persists across target restarts; reset failure rolls back and
  fails migration. First sync uploads new snapshot metadata and preserves the old
  remote device namespace for recovery. Arbitrary external copies of active DBs
  still require distinct identities or separate coordination.
- `epoch` changes only when that device must publish a replacement bootstrap snapshot.
- A device writes only its own head, snapshot and segment namespace.
- Snapshot, segment and checkpoint names are content addressed and immutable.
- Resource names are content addressed over the raw bytes when encryption is disabled. With a
  sync password, the digest is `HMAC-SHA256(session_key, plaintext_sha256)`, so devices using the
  same remote scope/password still deduplicate while the bucket does not expose the raw content
  hash and a different password cannot collide with the old resource namespace. Packs contain
  references, never a second inline copy of an uploaded resource.
- Preview images are device-local derived data: packs clear `preview_path` and `previewPath`, never
  create `resources/preview/` objects, and receivers can display the original image until a local
  preview is rebuilt.
- File `originalPath` metadata is also device-local. Outgoing preparation and both incoming
  resource paths remove it, including paths in older peers' packs; `files[].name` remains
  portable. Remote edits with unchanged resource identities retain the receiver's own original
  paths. Copying legacy records reuses a separate original name only when its bytes match the
  stored body, using bounded buffers; changed/missing/unreadable originals fall back to that body.
  Original-only entries cannot name a foreign file or directory. Local same-path pass-through
  files/directories remain usable. Reusing a separate name adds file comparison I/O and does not
  prevent external changes after comparison. No wire DTO layout or database schema changes.
- Fixed-width sequence numbers preserve lexical and numeric order for S3 `start-after` listing.

Metadata bincode decoding bounds String/Vec reservations using the verified raw input length:
the next power of two above 32 times that length, with a 64 KiB floor and the existing 1 GiB
ceiling. The expansion accommodates Rust DTO footprint and varint accounting. This applies to
metadata envelopes, pack chunks and fixed-integer pack headers, and never uses an untrusted
container count or compressed size as the budget. Tiny malformed inputs cannot reserve near
the global ceiling before reporting truncation. Valid large/dense records retain their wire
layout and writer limits; they can still use substantial memory within the protocol bounds.
The frozen `bincode 2` layout is a protocol decision, not a swappable dependency; the evaluation
of alternatives (wincode / postcard / rkyv) and why none is a drop-in replacement is recorded in
[`BINCODE_REPLACEMENT_EVAL.md`](BINCODE_REPLACEMENT_EVAL.md).

Normal discovery performs one paginated `v1/heads/` listing, which is O(device count). The client
retains a disposable per-scope/device head cache only after that head has been fully validated and
its advertised state has been published or applied. A later listing can skip the head body GET only
when its ETag and size match the cache and the cached epoch/sequence/segment still exactly match the
authoritative local publication state or peer cursor. `LastModified` is an additional mismatch
signal when both values are available, never the sole content identity. A missing ETag/size,
corrupt cache, changed listing metadata, restored SQLite state, or cursor mismatch falls back to a
normal GET/decode/validation. Segment listing starts after the last applied object key for that
device and is O(new segment count), including when a namespace contains more than S3's 1,000-object
page size.

## Wire envelopes

Every metadata object begins with an explicit magic, format version and object kind. The logical
payload is bincode encoded, zstd compressed and then optionally AES-256-GCM encrypted:

```text
magic | version | kind | flags | nonce? | compressed-or-encrypted payload
```

The provider-neutral engine, frozen wire DTOs and codecs live in the Tauri-independent
`clipboard-sync` crate. The desktop application implements `SyncRepository` over SQLite and
converts its storage/domain record into the wire DTO explicitly; future local schema
migrations must not silently change the positional v1 bincode layout.

- One sync run derives the encryption key once and reuses that key for all object envelopes.
- Immutable encrypted objects derive their nonce from the authenticated header and compressed
  plaintext. The same logical retry therefore produces the same ciphertext and content-addressed
  key, while distinct plaintexts receive distinct nonces with SHA-256 collision resistance.
  Equality is already visible from the immutable object key.
- A password mismatch or authentication failure is a hard error. Ciphertext is never retried as
  plaintext.
- Encrypted and unencrypted metadata objects are mutually exclusive for one configured scope: a
  client with a password rejects plaintext envelopes, and a client without one rejects encrypted
  envelopes. Before an uninitialized device publishes any bootstrap object, it authenticates an
  existing canonical device/checkpoint pointer when the namespace is non-empty. A wrong, removed,
  or changed password therefore fails before the new device writes a head.
- SHA-256 in an object name is computed over the final stored bytes, allowing corruption checks
  before decoding.
- Decoders enforce size, entry-count and decompression limits before allocating untrusted sizes.

Snapshots and checkpoints keep one immutable S3 object each, but their v1 payload is an internal
chunk stream rather than one monolithic bincode value. The small identity header is authenticated,
then deterministic batches of at most 2,048 records are independently bincode encoded, zstd
compressed and (when enabled) AES-256-GCM authenticated. A batch that exceeds the 16 MiB decoded
chunk target is bisected deterministically; a lone record cannot be split, so it is emitted as one
chunk up to the global 1 GiB uncompressed limit instead of being rejected. Publication
first creates a point-in-time SQLite copy, releases the live database lock, exports that copy in
bounded batches to a temporary pack file, and performs one streaming S3 PUT. Pull performs one
streaming GET to a temporary file and applies decoded batches inside one SQLite transaction; any
late chunk, authentication, count or cursor failure rolls the entire snapshot/checkpoint back.
Temporary files are removed on every success and failure path. Segments and small pointer objects
retain the compact single-envelope encoding, so the ordinary 200-record daily path adds no S3
requests and no chunk-container overhead.

Binary resources use the same `CLPSYNC1` format version with an internal resource object kind, but
are not bincode encoded or compressed. With a password they are streamed through fixed 1 MiB
AES-256-GCM chunks: a 20-byte authenticated-format header records the plaintext size, and each
non-empty chunk adds a 16-byte authentication tag. The nonce is deterministically derived from the
session key, canonical resource object key and chunk index; AAD binds the header, object key and
chunk index. This keeps retries byte-identical without loading the whole resource into memory.
Upload encryption writes a ciphertext temporary file and then uses the streaming S3 file PUT;
download writes a bounded ciphertext temporary file, authenticates/decrypts one chunk at a time to
a plaintext temporary file, verifies the keyed content identity, and only then atomically publishes
the local cache. Wrong passwords, truncation, header/size disagreement and modified chunks are hard
failures with no plaintext fallback. Reported resource traffic counts actual stored ciphertext
bytes, including header and tags.

The resource plaintext-size ceiling is 2 GiB, matching the maximum configurable
image/file limit; metadata packs retain their separate 1 GiB decoded-size ceiling.
Resources are processed in fixed chunks, and the declared plaintext size must
match the encrypted file size before decryption starts. Upgrade every receiving
client before publishing encrypted resources larger than 1 GiB: earlier clients
mistakenly applied the metadata ceiling to resource headers and reject them.
The header layout, key derivation and encrypted chunk format are unchanged.

Changing, adding or removing the password of an already initialized remote scope is not an in-place
operation. The existing namespace remains bound to its original encryption mode/key. The current
settings surface intentionally rejects such a change before publication; a future dedicated,
destructive rotation workflow must first materialize every referenced resource, delete the old v1
namespace, clear scope-local sync state, and republish under the new key. Merely editing the setting
never creates a mixed or partly unreadable namespace.

## Replicated record version

Every upsert and tombstone carries a deterministic version:

```text
(modified_at_ms, writer_device_id)
```

Versions compare lexicographically. The writer UUID is the stable tie-break when two clocks yield
the same millisecond. Applying the same or an older version is a no-op, making snapshot and segment
replay idempotent.

The local database stores the current writer beside each clipboard row and stores compact
tombstones separately. A remote apply runs in one transaction with changelog suppression enabled,
updates the search outbox normally, and never echoes the received mutation back to S3.

`last_used_at_ms` is device-local usage state, not replicated record content. Local-only updates to
that field neither advance the record version nor enter the sync outbox. Exported snapshots and
segments clear it; a remotely inserted row initializes it from `created_at_ms`, while later remote
content updates preserve the receiving device's current value.

Soft deletion is the replicated mutation boundary. Its trigger writes the winning tombstone and one
outbox delete; later permanent removal of an already-deleted row only reclaims local SQLite/resource
state and does not enqueue the same delete again. A direct hard delete of an active row remains a
replicated delete so non-recycle-bin cleanup paths cannot silently lose convergence.

## Bootstrap

Bootstrap order is intentionally upload-first after remote access has been authenticated, so an
existing local collection is not confused with records downloaded during the same first sync:

1. acquire the process-wide sync lock and authenticate an existing canonical pointer when the v1
   namespace is non-empty;
2. create a point-in-time SQLite copy, release the live database lock, assign the current device
   epoch and export active local records plus known tombstones in bounded batches;
3. upload all missing content-addressed resources;
4. upload one immutable bootstrap snapshot;
5. publish the device head only after the snapshot and resources are durable;
6. download the current global checkpoint, if any;
7. list every device head and apply snapshots/segments not covered by the checkpoint or local
   cursors;
8. persist cursors only in the same transaction that successfully applies a pack.

The snapshot pack contains resource references only. A failed resource upload aborts publication;
the head can never point to a snapshot with dangling resources.

Before any bootstrap or incremental publication, a device reconciles its own remote head. An exact
LIST ETag/size plus cached logical-head/local-publication-state match can prove it unchanged without
another body GET; otherwise the client reads and validates it. If the local publication state was
restored, lost, or otherwise differs from that head, the client first applies the remote device
history back into SQLite, rotates to a new epoch, and publishes one replacement bootstrap snapshot.
It never overwrites a newer or divergent remote head with an older local sequence. If the local
state claims initialization but the remote head is missing, the same epoch-rotation/bootstrap path
recreates it from the complete local materialized state.

## Incremental push

One repository run lease covers initialization, publication, pull and compaction.
For SQLite files, an exclusive nonblocking `.sync-run.lock` beside the canonical
database coordinates all connections and processes; in-memory repositories use
a local mutex. Busy or unavailable coordination refuses the run before remote I/O.
Storage migration holds the same lock with its source writer reservation until
restart on success. Failure/drop/crash releases ownership; runs never remove the
persistent lock file. This prevents a delayed earlier publisher from regressing a
newer successful head on the same database. Different databases or independent
copies with a shared device UUID are outside this per-database guarantee.

Local mutation triggers append compact outbox rows containing sequence, item id, operation and
version metadata. They do not copy binary resource bytes into SQLite.

For each push:

1. read a bounded sequence range and materialize the latest record state for affected ids;
2. coalesce repeated mutations of the same id within the selected range;
3. upload previously unseen resources;
4. encode, compress and upload an immutable segment;
5. overwrite only the local device head with the new published sequence and segment key;
6. advance the local published cursor and purge acknowledged outbox rows in one transaction.

Interrupted segments can be adopted before step 5, and an already published head can be
adopted between steps 5 and 6, only when the pending range still represents the complete
uploaded mutations. `SyncRepository::sync_outbox_range_matches_mutations` reads one SQLite
snapshot and compares item IDs, versions, payloads, tombstones and canonical resource references.
An old backup can reuse the same sequence numbers and item IDs for different edits; IDs alone
must never authorize acknowledgement. Local previews and materialized paths are normalized
without network I/O, while remote resource identities remain part of the comparison.
An unmatched orphan is discarded and live work is published; an unmatched published head takes
the pull/reset/bootstrap recovery path. Later edits can conservatively prevent adoption and cost
a republish or bootstrap, preserving pending work. The v1 wire format and database schema are
unchanged; receivers remain idempotent.

## Incremental pull

For each listed remote head:

1. skip the body GET only when listing ETag/size, cached logical state and the applied cursor all
   match; otherwise GET/decode the head and reject malformed ids, epochs, keys, hashes or sequence
   regressions;
2. if the epoch changed or the local cursor predates the advertised snapshot, apply that snapshot;
3. list segment keys strictly after the saved key and at or below the head's published sequence;
4. verify object-name hash, decrypt, decompress and decode with bounded limits;
5. validate canonical resource keys, strip them from device-local path fields, and stage compact
   per-item resource references without downloading blob bodies;
6. apply all mutations, resource references and the device cursor in one SQLite transaction, then
   best-effort persist the new disposable head cache.

An unmaterialized item can still be published in a later segment or checkpoint: scope-aware export
restores its stored canonical keys. Local image/file paths remain either usable paths on this device
or absent; an S3 object key is never written into a field consumed as a local filesystem path.

Copy, double-click paste, detail, fullscreen, save-as, or an explicit first drag attempt may request
materialization. The command verifies an existing local path by digest before network I/O, shares one
in-flight download per remote scope/object key, streams into a bounded temporary file, verifies the
canonical SHA-256 and atomically renames it. Every resource path for the item is then written in one
SQLite transaction while retaining the remote references; this local cache update neither advances
the replicated version nor enters the sync outbox. A failed or stale reference leaves the whole path
set unchanged. Images are sent to the local thumbnail worker after success; hovering/listing never
downloads body resources, and a drag with no path is cancelled until the user retries after download.

Segment ranges must be continuous: the next object begins at exactly `cursor.sequence + 1`.
Missing/overlapping ranges, an unavailable bootstrap snapshot, or another incomplete chain triggers
a forced global-checkpoint apply and one pull retry. A database with no peer cursors applies the
current checkpoint before scanning heads, so a fresh fourth device does not need compacted peer
history. Checkpoint mutation state, the complete cursor vector, generation and digest commit in one
SQLite transaction. If the current immutable checkpoint is corrupt or missing, the retained
previous checkpoint is tried; ordinary devices with cursors do not download checkpoint bodies on
idle runs.

Objects newer than the downloaded head are ignored until a later run. This makes the head the
publication barrier and prevents observing a partially uploaded batch.

Head parsing, download, validation and application errors are isolated per remote device. A bad
peer increments the run's `failedPeers` count and is reported as a partial run, while remaining
device heads continue in lexical order. Failure to list the head namespace remains a whole-run
error because discovery cannot proceed safely.

## Global checkpoint and safe garbage collection

`checkpoint.bin` points to one immutable global checkpoint and carries an ETag-protected generation
plus a vector clock of `{device_id, epoch, sequence}` entries. Each database stores the vector of
the last checkpoint it successfully applied or published in `sync_checkpoint_cursors`; that compact
local baseline lets an idle run decide that compaction is not due without reading `checkpoint.bin`.

Compaction is due when no local checkpoint baseline exists, when a known device disappears, when a
known device changes epoch or regresses, or when accumulated new history reaches 50,000. Existing
devices contribute sequence advance. A newly observed device contributes the larger of its trusted
bootstrap snapshot record count and published sequence; an empty device therefore joins and
bootstraps from the retained checkpoint without immediately re-uploading the complete materialized
state. Missing trustworthy head/snapshot accounting remains conservative and triggers compaction.
A run with a failed peer can publish a checkpoint of its known state, but defers
deleting covered history so lagging peers retain their recovery path. The compactor
also skips publication while local outbox state is not fully represented by the
published local sequence.

A compactor:

1. freezes the locally published device state plus every successfully applied peer cursor;
2. reads and validates the current checkpoint pointer/body only when the local baseline says work
   is due, rejecting a candidate that drops a known device or regresses a sequence in the same epoch;
3. creates a point-in-time SQLite copy, exports the complete materialized state including
   tombstones in bounded batches, and uploads missing content-addressed resources without holding
   the live database lock across network I/O;
4. writes one immutable checkpoint containing that complete winning state and frozen vector;
5. conditionally replaces `checkpoint.bin` with `If-Match` (or `If-None-Match: *` initially), then
   immediately reads the pointer back and requires the exact published bytes (or observes a
   strictly newer, non-regressing concurrent winner);
6. only after that durable read-back succeeds, deletes snapshots and segments covered by the
   immediately previous checkpoint vector; keys under a covered segment prefix that do not parse
   as canonical segments (a directory marker, or a partial or foreign upload) are skipped rather
   than aborting the pass, so one stray object cannot block compaction;
7. if enabled, checks resource references: `referenceScan` decodes every surviving checkpoint, snapshot and
   segment; `manifest` reads the per-checkpoint `resource-refs/` sidecars and falls back to a pack
   decode when a sidecar is missing or invalid. Both modes retain **all resource bodies**, including
   old unreferenced objects, and only prune sidecars for absent checkpoints below the verified
   head generation. v1 has no lease/fence coordinating a peer's HEAD reuse and later publication
   with DELETE; object age and a second reference scan cannot close that race. Safe body
   reclamation requires a protocol change. Settings state this limitation;
8. retains the current and immediately previous checkpoints and atomically records the new local
   baseline only after cleanup completes.

Concurrent compactors are safe: only a conditional pointer update winner whose pointer is durably
read back may perform garbage collection. A provider that reports success but loses or changes the
pointer causes a hard failure before any history deletion or local generation advance. A delayed
winner never prunes a checkpoint pack from its own or a higher generation;
same-generation losing candidates are therefore harmless and become eligible only after a later
generation advances. Cleanup is restartable: if the pointer was published but the process stopped
before GC/local-baseline recording, a later run with the same vector revalidates the checkpoint and
finishes cleanup. A segment crossing a checkpoint boundary is retained. Tombstones are never
discarded merely because the corresponding live row is absent; dropping them would allow an offline
device to resurrect deleted records.

When GET omits the pointer ETag, compaction recovers it with HEAD and a second GET
that must match the original pointer bytes. It then still uses `If-Match`; a later
concurrent winner makes the write fail without collection. If both GET and HEAD
omit ETags, or the verification GET observes different bytes, the run defers
compaction and GC while normal record publication and pull continue. An initial
checkpoint still uses create-only publication. Read-back after an unconditional
replacement cannot protect a newer generation from being overwritten.

## Obsolete-state deletion boundary

There is no reader, migration or fallback for the old baseline/oplog format. During first v1
initialization of a configured remote scope, the client directly deletes the obsolete remote data:

- top-level objects whose name starts with `baseline-`;
- top-level objects whose name starts with `oplog-`;
- every object strictly below the old `resources/` prefix;
- the obsolete local pool-manifest file for that exact remote scope.

Deletion rules:

1. list the exact configured prefix with full pagination;
2. normalize and validate every candidate key before deleting it;
3. never delete the configured prefix itself, a parent prefix, or any object below `v1/`;
4. mark remote preparation complete only after every selected delete succeeds;
5. publish no v1 head until cleanup and the bootstrap snapshot both succeed.

Local clipboard records remain intact. All discarded sync-only tables/state, old remote objects
and the obsolete local pool manifest are deleted, not converted.

## Performance acceptance criteria

Default-ignored release benchmarks use an explicitly configured disposable S3-compatible server,
three independent SQLite databases with 100,000 distinct text/metadata records each, then 200 new
records per device. Every run owns a random `clipboard-sync-benchmark/{uuid}/...` object prefix and
deletes only that prefix. The transport counters measure actual HTTP PUT/GET/HEAD/LIST/DELETE
requests, LIST continuation pages, payload bytes and method time; repository timers separate pack
export/encoding from snapshot, checkpoint and segment apply time. Binary-resource encryption,
streaming transfer and on-demand materialization are covered by the encrypted-resource
real-S3 smoke (`sync::v1::s3_smoke::real_s3_encrypted_resource_materializes_across_devices`)
plus the engine's `MemoryStore` resource tests, rather than fabricating 300,000 large blobs
in the metadata workload.

The implementation is accepted only when:

- after cache warmup, an idle sync performs one O(device count) head listing, zero head body GETs,
  and transfers no snapshot/segment/resource bodies; stores without listing ETags safely fall back
  to head GETs;
- one device's incremental sync transfers only its new segment, changed head and new resources;
- another device downloads only that segment and resources it does not already have;
- first convergence produces the 300,000-record union without echo-generated outbox rows;
- replaying any snapshot or segment changes zero already-current rows;
- listing and pulling remain correct beyond 1,000 segment objects;
- a checkpointed namespace can delete only vector-covered history and still bootstrap a fresh
  fourth database to the same materialized state;
- encrypted corruption and wrong-password cases fail explicitly without applying partial data.

Benchmarks must report elapsed encode/decode/apply time, peak pack size, SQLite file growth, S3 PUT/
GET/LIST/DELETE counts and total uploaded/downloaded bytes. Correctness gates precede performance
claims.

### Transport retry policy

Every S3 request goes through `s3::send_with_retry`. It allows four attempts with exponential
backoff (250 ms doubling to a 4 s cap) and retries only two classes: the statuses 429, 500, 502,
503 and 504, and the transport errors `is_timeout`, `is_connect`, and `is_request`. Everything
else is returned to the caller on the first response. Deliberately not retried: 412, which the
conditional-put path models as `PreconditionFailed` so the caller can re-read the ETag and
re-decide; 403, an authorization decision; 404, a normal "absent" answer that callers branch on;
and 501/505, which are permanent server configuration problems. `is_body` is excluded from the
transport class because a body error means the request was already on the wire. A `Retry-After`
delta-seconds hint overrides the computed backoff, capped at the same ceiling; an HTTP-date hint is
ignored rather than misread as seconds.

The retry covers only the request/response exchange, never a partially applied body. Each streaming
attempt re-opens its source inside the builder closure, and the streaming download creates its
destination only after a response arrives, so an attempt either transferred an object completely or
transferred nothing. The in-memory upload path hashes its payload before signing and re-sends
through a `SharedBuffer` over one `Arc`, so a retry over a payload at the 256 MiB protocol ceiling
costs a refcount bump rather than a copy.

### Cooperative cancellation

`sync_database_cancellable` accepts a `CancellationToken`. The synchronous engine uses a
thread-local scope that is restored on return or panic; its HTTP facade captures the token
before entering async execution. Engine phase boundaries, outbox/peer/GC loops and resource
hash/encryption chunks observe it. Snapshot/checkpoint iterators check before and after every
batch, including EOF, turning cancellation into an error so the whole SQLite apply rolls back.
Individual completed commits are retained; cancellation does not undo previously synced peers.

S3 requests use async reqwest through one shared two-thread Tokio runtime. Response-header,
upload/body and retry-backoff waits race the token. Cancellation drops the I/O future;
there are no detached per-request blocking threads. Upload input reads are bounded to 64 KiB
per poll. Download errors remove owned partial files. Conditional PUT headers, SigV4,
size limits and v1 formats are unchanged. An already committed remote object can survive
cancellation; immutable objects remain retryable and heads/cursors advance only at existing
publication boundaries. This is cooperative cancellation, not a distributed rollback.

The settings panel polls the process-wide sync operation every 500 ms and can cancel its
current ID. Each run has its own child token, so cancellation does not disable later
manual or automatic runs. `sync_database_with_progress` observes preparing, discovery,
upload, download and compaction phases; no overall percentage is estimated.

Desktop shutdown cancels the root shared by manual and automatic runs before joining workers.
The operation registry rejects new tasks, cancels tags/backups/sync and waits up to 30 seconds.
Auto-stop also cancels its child token. Its separate 30-second join fallback still protects against local
filesystem/SQLite/OS calls that cannot be preempted; these waits do not bound total exit time.
Cancellation persists `cancelled` status;
history invalidation also runs on errors so earlier committed peers become visible.

Local tests cover stalled response headers, upload and partial download, retry interruption,
partial-download removal, publication cancellation before heads, orphan retry and transaction
rollback at the terminal snapshot/checkpoint batch. Real cloud interruption and native app exit
timing are separate integration checks; the loopback-link evidence below covers those paths.

The opt-in real-S3 smoke additionally cancels after successful snapshot and segment PUTs:
the head remains unchanged, pending local entries survive, and retry converges two devices
without duplicate records. It also injects cancellation at each namespace-rotation boundary
(mid-materialize, mid-publish, after the pointer, mid-delete, mid-repoint) and checks the
documented recoverable state. The full real-S3 smoke suite (16 cases as of 2026-12-28)
passed on local rustfs. These deterministic boundary tests are separate from cancellation of
an in-flight WAN transfer or measurement of native process exit.

### WAN interruption and native exit evidence

`scripts/sync-wan-proxy.mjs` is a dependency-free Node loopback TCP proxy for a plain HTTP S3
endpoint. It forwards `127.0.0.1:9201` to `127.0.0.1:9200` by default and can add per-chunk
latency (`--delay-ms`), cap each direction (`--throttle-kbps`), destroy matching PUTs after a
number of body bytes reached upstream (`--drop-first-put`, `--drop-put-count`,
`--drop-min-bytes`, `--drop-after-bytes`), and write live counters to `--status-file`. Point
`CLIPBOARD_S3_TEST_ENDPOINT` at `--listen`; TLS is not supported.

Evidence collected on 2026-12-28 (Windows 11 Pro, embedded debug build from
`npx tauri build --debug --no-bundle`, isolated profile, local rustfs 1.0.1, 600 synthetic items,
~416 KiB snapshot pack):

1. **Delayed link, cancellation suite.** With `--delay-ms 20`,
   `real_s3_cancelled_publications_retry_without_losing_pending_records` passed (15.25 s) and
   the five rotation cancellation smokes passed (5 passed / 0 failed, 57.37 s). This runs the
   deterministic cancellation boundaries over a slow link; it is not a mid-transfer link drop.
2. **WAN connection drop.** With
   `--delay-ms 5 --drop-first-put --drop-min-bytes 4096 --drop-put-count 4 --drop-after-bytes 65536`,
   each snapshot PUT (416,519 bytes) was destroyed after 65,536 bytes reached upstream (4 dropped
   PUTs). One drop was absorbed by the transport's transparent retry in an earlier single-drop run;
   four drops exhausted `MAX_SEND_ATTEMPTS`, and the worker logged
   `[auto-sync] failed: streaming upload failed: error sending request for url (…/snapshots/…pack)`.
   After the failure the local database kept 600 items with outbox 0 and no head cache, while the
   remote prefix contained only `namespace.json` (no head or snapshot). Restarting against a
   healthy proxy completed publication in 1,668 ms (head cache `snapshot_record_count: 600`, five
   remote objects including head, snapshot pack and checkpoint files); a second isolated device
   then pulled all 600 items in 2,176 ms.
3. **Native exit during an active PUT.** With `--delay-ms 5 --throttle-kbps 64 --status-file`,
   sync started 600 items and the main window was closed once the status file reported an active
   snapshot PUT with 130,338 of 416,397 bytes forwarded upstream. The process exited in 153 ms
   (idle-exit baseline 159 ms on the same build and profile), so exit was not delayed by the
   in-flight transfer. The remote prefix still contained only `namespace.json` (no head or
   snapshot), and the local database kept 600 items with outbox 0 and no head cache. Relaunching
   against a healthy proxy completed publication in 1,490 ms and the second device converged 600
   items in 1,788 ms; later idle exits measured 156–182 ms.

These runs use a loopback proxy rather than a real cloud WAN and measure Windows only. Exit timing
is wall time from closing the main window to process termination. They complement the
deterministic boundary tests above; macOS/Linux native exit timing remains unmeasured.

### Real S3 benchmark commands

The server and bucket are opt-in. Never point these tests at a prefix containing user data.

`MemoryStore` proves engine semantics, not the wire: only a real server can confirm our SigV4
signing, path-style addressing, conditional writes, ETag quoting, and ListObjectsV2 continuation
tokens. Two harnesses exist, both `#[ignore]`d and both skipping cleanly when
`CLIPBOARD_S3_TEST_ENDPOINT` is unset:

| Target                        | Runtime                      | Scope                                                                                                                                                                                                                                                                 |
| ----------------------------- | ---------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `sync::v1::s3_smoke`          | ~10 s CI / ~80 s local debug | Correctness smoke: two-device convergence, idle steady-state transfer counts, conditional-write/ETag contract, namespace rotation and its cancellation boundaries, GC sidecars, and the in-memory segment-read budget. Run this after any transport or engine change. |
| `sync::v1::scale_bench::s3_*` | ~60 s+                       | The 1001-segment pagination and three-device scale benchmarks. Needs the optimized profile to reproduce the documented numbers.                                                                                                                                       |

On Windows, `scripts/sync-s3-test.ps1` provisions a pinned rustfs release, verifies its published
SHA-256, starts it on a loopback port, exports the variables below, runs the tests, and stops it.
Nothing is installed system-wide and no server binary is committed; the archive lands under the
gitignored `.tools/` directory.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/sync-s3-test.ps1            # smoke
powershell -ExecutionPolicy Bypass -File scripts/sync-s3-test.ps1 -Test all  # smoke + benchmarks
```

The same variables drive a hand-provisioned server (any S3-compatible implementation works):

```powershell
$env:CLIPBOARD_S3_TEST_ENDPOINT = "http://127.0.0.1:9200"
$env:CLIPBOARD_S3_TEST_REGION = "us-east-1"
$env:CLIPBOARD_S3_TEST_BUCKET = "clipboard-sync-codex-test"
$env:CLIPBOARD_S3_TEST_ACCESS_KEY = "..."
$env:CLIPBOARD_S3_TEST_SECRET_KEY = "..."
$env:CLIPBOARD_S3_TEST_PASSWORD = "..." # optional, recommended

cargo test --manifest-path src-tauri/Cargo.toml --lib `
  sync::v1::scale_bench::s3_segment_listing_paginates_beyond_one_thousand_objects `
  -- --ignored --exact --nocapture

cargo test --manifest-path src-tauri/Cargo.toml --lib `
  sync::v1::scale_bench::s3_three_device_target_scale_benchmark `
  -- --ignored --exact --nocapture
```

### Isolation contract

The bucket is shared and idempotently created (`ensure_test_bucket`); every run writes under a random
object prefix and deletes only that prefix on drop. Never point these tests at a bucket that holds
user data.

Every object read into memory is bounded by `MAX_IN_MEMORY_PROTOCOL_OBJECT_BYTES` (256 MiB), and `put_s3_object` refuses locally to publish above it, so a conforming publisher never leaves an object that a conforming reader would reject. Segment batches are entry-bounded rather than byte-bounded, so a pathologically large capture burst surfaces as a publication error instead of a permanently unreadable segment.

The head cache is recorded while a head is published, so the first converged run after a publication
legitimately re-reads the objects that were just written. The steady state is the _second_
converged run, which the smoke test asserts performs listing only and transfers no object body.

The pagination benchmark publishes 1,001 one-record segments, requires at least one heads LIST page
plus two segment LIST pages, applies all 1,001 records and compares streaming SQLite content
digests. The target-scale benchmark verifies the 300,000-record initial union, the 300,600-record
daily union, zero remaining sync outbox rows, steady-state idle traffic, two threshold checkpoint
generations with vector-bounded GC, and a fresh fourth database bootstrapped solely from retained
v1 state.

### 2026-08-13 Windows baseline

Historical optimized numbers below are not a local build recipe. Extreme release
overrides belong only to GitHub Actions `release.yml`; local benchmark runs retain
the repository's development profile and will be slower.

An isolated MinIO `RELEASE.2025-09-07T16-13-09Z` instance on the local machine produced this
correctness/performance baseline with encrypted metadata and the extreme release profile above:

- 1,001-segment pagination: publish 5.366 s; pull/apply 961 ms; the pull issued 3 LIST requests and
  1,002 GET requests, then matched the source digest.
- Initial three-device convergence: 300,000 records with identical streaming content digests; the
  largest observed bootstrap encode was 38.584 s and the largest observed checkpoint apply was
  33.882 s.
- Daily workload: each device published 200 records; the two non-empty receiving applies completed
  in about 126 ms and 66 ms on the final pull passes.
- Warm idle: about 26 ms per device, exactly 1 LIST request and 0 PUT/GET/HEAD/DELETE requests, with
  0 snapshot/segment/resource body bytes transferred. LIST response bytes are transport overhead
  and are reported separately from engine object-body traffic.
- Checkpoint/GC: each 50,000-sequence wave coalesced into 5 uploaded mutations at a 10,000-entry
  segment limit; after the second generation the namespace retained 5 current segments, 2
  checkpoints, no obsolete snapshots and about 29.9 MB total metadata objects.
- Fresh fourth database: applied all 300,600 records from retained checkpoint state in about 51 s,
  uploaded only its 359-byte empty snapshot/head pair (2 PUTs), did not advance the checkpoint or
  delete history, and observed about 232 MB peak process RSS across the complete benchmark.

These numbers are a regression baseline for this machine and server, not universal latency limits.
The correctness assertions and request/body-count invariants are the portable acceptance criteria.
