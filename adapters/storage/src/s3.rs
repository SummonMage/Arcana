//! S3-compatible object sync (Phase 2a).
//!
//! [`S3Remote`] adapts an S3 (or S3-compatible) bucket to the
//! [`RemoteStore`](arcana_storage::sync::RemoteStore) trait consumed by the
//! `push_missing` / `pull_missing` algorithms in `arcana_storage::sync`, so
//! the sync semantics — interrupted uploads, corrupt downloads, missing
//! objects — are tested here without a network.
//!
//! # Transport injection
//!
//! The module splits the problem in two:
//!
//! - [`S3Remote`] owns the *policy*: it maps a [`Digest`] to an object key
//!   via [`key_for_digest`] and delegates every operation to a
//!   [`HttpTransport`] implementation. Because the transport is a trait
//!   object-free generic parameter (`S3Remote<T: HttpTransport>`), tests can
//!   inject an in-memory [`MockTransport`](crate::s3::tests) and exercise
//!   every sync path deterministically.
//! - [`UreqTransport`] is the *real* transport: it speaks the S3 REST API
//!   over HTTP (via `ureq`) and signs every request with AWS SigV4 using the
//!   pure, testable [`sign_request`] function. It is only ever constructed,
//!   never exercised, in the unit tests — no test touches the network.
//!
//! # Key layout
//!
//! Object keys mirror [`LocalStore`]'s sharded layout
//! (`objects/sha256/<first2>/<digest>`), so a synced bucket can be restored
//! 1:1 into a local store directory.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use arcana_storage::sync::{RemoteStore, SyncError};
use arcana_storage::Digest;
use hmac::{Hmac, Mac};
use sha2::{Digest as Sha2Digest, Sha256};

/// Errors surfaced by the S3 transport layer.
#[derive(Debug, thiserror::Error)]
pub enum S3Error {
    /// The object does not exist under the given key.
    #[error("object not found: {0}")]
    NotFound(String),

    /// The endpoint answered with an unexpected HTTP status.
    #[error("unexpected HTTP status {status} for object `{key}`")]
    InvalidStatus { status: u16, key: String },

    /// A connection-level failure (DNS, TCP, TLS, timeout, body read).
    #[error("transport error: {0}")]
    Transport(String),
}

impl From<S3Error> for SyncError {
    /// Map a transport error onto the sync-layer vocabulary.
    ///
    /// A missing object becomes [`SyncError::NotFound`] carrying the object
    /// key as detail (the sync layer only needs a human-readable reason).
    /// Status and connection failures both collapse into
    /// [`SyncError::Transport`] with the rendered message, since the sync
    /// report distinguishes stages (`Upload`/`Download`) but not transport
    /// causes.
    fn from(err: S3Error) -> Self {
        match err {
            S3Error::NotFound(key) => SyncError::NotFound(key),
            other => SyncError::Transport(other.to_string()),
        }
    }
}

/// The minimal HTTP surface [`S3Remote`] needs from an S3 bucket.
///
/// Implementations translate keys into wire-level operations. The real
/// implementation is [`UreqTransport`]; tests use an in-memory mock so the
/// sync algorithms can be exercised without a network.
pub trait HttpTransport: Send + Sync {
    /// Upload `bytes` under `key`, overwriting any previous content.
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), S3Error>;

    /// Download the object stored under `key`.
    ///
    /// Implementations are not required to re-hash the returned bytes; the
    /// sync algorithms verify digests themselves.
    fn get(&self, key: &str) -> Result<Vec<u8>, S3Error>;

    /// Whether an object exists under `key`, without transferring its body.
    fn head(&self, key: &str) -> Result<bool, S3Error>;

    /// Fetch a validated range when supported. `None` asks the caller to
    /// fall back to a full GET (for example, an endpoint ignoring Range).
    fn get_range(
        &self,
        _key: &str,
        _start: u64,
        _end: u64,
        _total: u64,
    ) -> Result<Option<Vec<u8>>, S3Error> {
        Ok(None)
    }
}

/// Connection settings for an S3-compatible endpoint.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct S3Config {
    /// Endpoint base URL, e.g. `https://s3.example.com`. A trailing slash is
    /// tolerated and normalized away by [`object_url`](Self::object_url).
    pub endpoint: String,
    /// Bucket name.
    pub bucket: String,
    /// Region used for SigV4 signing, e.g. `us-east-1`.
    pub region: String,
    /// Access key ID.
    pub access_key: String,
    /// Secret access key.
    pub secret_key: String,
}

/// A nonempty project namespace made up of URL-safe path segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPrefix(String);

impl ProjectPrefix {
    /// Reject empty and dot segments, URL escaping, and path separators other than `/`.
    pub fn new(prefix: impl Into<String>) -> Result<Self, S3Error> {
        let prefix = prefix.into();
        if prefix.len() > 512
            || prefix.split('/').any(|segment| {
                segment.is_empty()
                    || matches!(segment, "." | "..")
                    || !segment
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            })
        {
            return Err(S3Error::Transport("invalid project prefix".into()));
        }
        Ok(Self(prefix))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl S3Config {
    /// Build the full object URL `{endpoint}/{bucket}/{key}`.
    ///
    /// Any trailing slashes on the endpoint are trimmed first, so both
    /// `https://s3.example.com` and `https://s3.example.com/` yield the same
    /// URL. The key is appended verbatim (keys produced by
    /// [`key_for_digest`] contain only URL-safe characters).
    pub fn object_url(&self, key: &str) -> String {
        let endpoint = self.endpoint.trim_end_matches('/');
        format!("{endpoint}/{}/{key}", self.bucket)
    }

    /// The authority (`host[:port]`) of the endpoint, used as the value of
    /// the `host` header in the SigV4 canonical request.
    ///
    /// The URL scheme is stripped and everything from the first `/` onward
    /// (path, if any) is dropped; an endpoint without a scheme is taken
    /// verbatim up to the first `/`.
    fn endpoint_host(&self) -> String {
        let without_scheme = match self.endpoint.find("://") {
            Some(i) => &self.endpoint[i + 3..],
            None => self.endpoint.as_str(),
        };
        let authority = match without_scheme.find('/') {
            Some(i) => &without_scheme[..i],
            None => without_scheme,
        };
        authority.to_string()
    }
}

/// The object key for a digest: `objects/sha256/<first2>/<digest>`.
///
/// This mirrors [`LocalStore`]'s sharded layout (two-level fan-out by the
/// first two hex characters), so a synced bucket can be restored 1:1 into a
/// local store. Digests that are not 64-char lowercase hex (e.g. digests
/// from a different hash) fall back to `objects/sha256/<digest>` with no
/// sharding, keeping the function total.
pub fn key_for_digest(digest: &Digest) -> String {
    if Digest::is_valid_hex(&digest.0) {
        format!("objects/sha256/{}/{}", &digest.0[..2], digest.0)
    } else {
        format!("objects/sha256/{}", digest.0)
    }
}

/// Hex SHA-256 of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// HMAC-SHA256 of `data` under `key`.
///
/// `hmac` 0.12 derives a block-sized key internally (hashing oversized keys,
/// zero-padding short ones), so `new_from_slice` only errors in exotic
/// configurations; the fallback chain keeps this helper total without
/// panicking. The final `Err` arm is unreachable for SHA-256 (a 32-byte
/// digest always fits the 64-byte block).
fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mac_result = Hmac::<Sha256>::new_from_slice(key)
        .or_else(|_| Hmac::<Sha256>::new_from_slice(&Sha256::digest(key)))
        .or_else(|_| Hmac::<Sha256>::new_from_slice(&[0u8; 32]));
    let mut mac = match mac_result {
        Ok(mac) => mac,
        Err(_) => return Vec::new(),
    };
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// Compute the AWS SigV4 signature for an S3 request.
///
/// This is a pure, deterministic function: the same inputs always produce
/// the same 64-character lowercase-hex signature, so signing is testable
/// without a network.
///
/// # What is signed
///
/// The canonical request follows the AWS SigV4 structure:
///
/// ```text
/// PUT|GET|HEAD\n
/// /{bucket}/{key}\n          (canonical URI, unencoded)
/// \n                          (canonical query string — always empty here)
/// host:{host}\n
/// x-amz-content-sha256:{payload_hash}\n
/// x-amz-date:{now}\n
/// \n
/// host;x-amz-content-sha256;x-amz-date\n
/// {payload_hash}
/// ```
///
/// Scope decisions, documented deliberately:
///
/// - **Canonical headers are limited to `host`, `x-amz-content-sha256` and
///   `x-amz-date`.** Only these three headers are signed; callers must send
///   exactly these (plus `Authorization`). No other headers, content-type or
///   content-length are included, keeping the signature stable across
///   clients.
/// - **The payload is hashed, not signed literally**: the canonical request
///   carries the hex SHA-256 of the body, and the `x-amz-content-sha256`
///   header carries the same value (S3's `STREAMING-AWS4-HMAC-SHA256-PAYLOAD`
///   and `UNSIGNED-PAYLOAD` alternatives are not used).
/// - **The canonical URI is the unencoded `/{bucket}/{key}`.** Keys produced
///   by [`key_for_digest`] are URL-safe, so percent-encoding is a no-op for
///   them; keys with special characters would need encoding before signing.
/// - **The query string is always empty** (no presigned URLs, no subresources).
///
/// The string-to-sign is
/// `AWS4-HMAC-SHA256\n{now}\n{date_scope}/{region}/s3/aws4_request\n`
/// followed by the hex SHA-256 of the canonical request, and the signing key
/// is the HMAC-SHA256 chain
/// `AWS4{secret}` → `date_scope` → `region` → `s3` → `aws4_request`.
///
/// # Arguments
///
/// - `now`: an ISO-8601 basic timestamp, e.g. `20261221T000000Z`.
/// - `date_scope`: the date portion of `now`, e.g. `20261221`. Callers must
///   keep the two consistent; this function does not re-derive the scope.
pub fn sign_request(
    config: &S3Config,
    method: &str,
    key: &str,
    body: &[u8],
    now: &str,
    date_scope: &str,
) -> String {
    let host = config.endpoint_host();
    let payload_hash = sha256_hex(body);

    let canonical_request = format!(
        "{method}\n/{bucket}/{key}\n\nhost:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{now}\n\nhost;x-amz-content-sha256;x-amz-date\n{payload_hash}",
        bucket = config.bucket,
    );

    let credential_scope = format!(
        "{date_scope}/{}/{}/s3/aws4_request",
        date_scope, config.region
    );
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{now}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{}", config.secret_key).as_bytes(),
        date_scope.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, config.region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");

    hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()))
}

/// The full `Authorization` header value for a signed request.
///
/// Pairs with [`sign_request`]; the signed-header list matches exactly the
/// headers that function signs.
fn authorization_header(config: &S3Config, signature: &str, date_scope: &str) -> String {
    format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{date_scope}/{region}/s3/aws4_request, \
SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={signature}",
        access_key = config.access_key,
        date_scope = date_scope,
        region = config.region,
    )
}

/// An [`S3Remote`] backed by real HTTP calls to an S3-compatible endpoint.
///
/// Every request is signed with [`sign_request`] (AWS SigV4) using a
/// timestamp derived from the system clock. The transport holds its own
/// `ureq::Agent`, so instances are independent and `Send + Sync`.
pub struct UreqTransport {
    config: S3Config,
    agent: ureq::Agent,
}

impl UreqTransport {
    /// Create a transport for `config` with a default `ureq` agent.
    pub fn new(config: S3Config) -> Self {
        Self {
            config,
            agent: ureq::Agent::new_with_defaults(),
        }
    }

    /// The current UTC time as `(iso8601_basic, date_scope)`, e.g.
    /// `("20261221T000000Z", "20261221")`.
    fn timestamp() -> Result<(String, String), S3Error> {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| S3Error::Transport(format!("system clock before UNIX epoch: {e}")))?;
        let (y, m, d, h, mi, s) = civil_from_unix(secs.as_secs());
        Ok((
            format!("{y:04}{m:02}{d:02}T{h:02}{mi:02}{s:02}Z"),
            format!("{y:04}{m:02}{d:02}"),
        ))
    }

    /// Build the signed headers (host, payload hash, date, authorization)
    /// for `method` on `key` with `body`.
    fn signed_headers(
        &self,
        method: &str,
        key: &str,
        body: &[u8],
    ) -> Result<Vec<(String, String)>, S3Error> {
        let (now, date_scope) = Self::timestamp()?;
        let signature = sign_request(&self.config, method, key, body, &now, &date_scope);
        let authorization = authorization_header(&self.config, &signature, &date_scope);
        Ok(vec![
            ("host".to_string(), self.config.endpoint_host()),
            ("x-amz-content-sha256".to_string(), sha256_hex(body)),
            ("x-amz-date".to_string(), now),
            ("authorization".to_string(), authorization),
        ])
    }

    fn apply_headers<B>(
        &self,
        builder: ureq::RequestBuilder<B>,
        headers: &[(String, String)],
    ) -> ureq::RequestBuilder<B> {
        let mut builder = builder;
        for (name, value) in headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        builder
    }
}

impl HttpTransport for UreqTransport {
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), S3Error> {
        let url = self.config.object_url(key);
        let headers = self.signed_headers("PUT", key, bytes)?;
        let builder = self.apply_headers(self.agent.put(url.as_str()), &headers);
        let response = builder.send(bytes).map_err(|e| match e {
            ureq::Error::StatusCode(status) => S3Error::InvalidStatus {
                status,
                key: key.to_string(),
            },
            other => S3Error::Transport(other.to_string()),
        })?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(S3Error::InvalidStatus {
                status,
                key: key.to_string(),
            })
        }
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, S3Error> {
        let url = self.config.object_url(key);
        let headers = self.signed_headers("GET", key, &[])?;
        let builder = self.apply_headers(self.agent.get(url.as_str()), &headers);
        let response = builder.call().map_err(|e| match e {
            ureq::Error::StatusCode(404) => S3Error::NotFound(key.to_string()),
            ureq::Error::StatusCode(status) => S3Error::InvalidStatus {
                status,
                key: key.to_string(),
            },
            other => S3Error::Transport(other.to_string()),
        })?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(S3Error::InvalidStatus {
                status,
                key: key.to_string(),
            });
        }
        response
            .into_body()
            .read_to_vec()
            .map_err(|e| S3Error::Transport(e.to_string()))
    }

    fn get_range(
        &self,
        key: &str,
        start: u64,
        end: u64,
        total: u64,
    ) -> Result<Option<Vec<u8>>, S3Error> {
        let url = self.config.object_url(key);
        let headers = self.signed_headers("GET", key, &[])?;
        let builder = self.apply_headers(self.agent.get(url.as_str()), &headers);
        let response = builder
            .header("range", format!("bytes={start}-{end}"))
            .header("accept-encoding", "identity")
            .call()
            .map_err(|error| match error {
                ureq::Error::StatusCode(404) => S3Error::NotFound(key.to_string()),
                ureq::Error::StatusCode(status) => S3Error::InvalidStatus {
                    status,
                    key: key.to_string(),
                },
                other => S3Error::Transport(other.to_string()),
            })?;
        if response.status().as_u16() == 200 {
            return Ok(None);
        }
        if response.status().as_u16() != 206 {
            return Err(S3Error::InvalidStatus {
                status: response.status().as_u16(),
                key: key.to_string(),
            });
        }
        let expected = format!("bytes {start}-{end}/{total}");
        if response
            .headers()
            .get("content-range")
            .and_then(|header| header.to_str().ok())
            != Some(expected.as_str())
        {
            return Err(S3Error::Transport("unexpected Content-Range".into()));
        }
        let length = end - start + 1;
        let mut body = Vec::new();
        response
            .into_body()
            .as_reader()
            .take(length + 1)
            .read_to_end(&mut body)
            .map_err(|error| S3Error::Transport(error.to_string()))?;
        if body.len() as u64 != length {
            return Err(S3Error::Transport("incomplete range body".into()));
        }
        Ok(Some(body))
    }

    fn head(&self, key: &str) -> Result<bool, S3Error> {
        let url = self.config.object_url(key);
        let headers = self.signed_headers("HEAD", key, &[])?;
        let builder = self.apply_headers(self.agent.head(url.as_str()), &headers);
        match builder.call() {
            Ok(response) => {
                let status = response.status().as_u16();
                if (200..300).contains(&status) {
                    Ok(true)
                } else if status == 404 {
                    Ok(false)
                } else {
                    Err(S3Error::InvalidStatus {
                        status,
                        key: key.to_string(),
                    })
                }
            }
            Err(ureq::Error::StatusCode(404)) => Ok(false),
            Err(ureq::Error::StatusCode(status)) => Err(S3Error::InvalidStatus {
                status,
                key: key.to_string(),
            }),
            Err(other) => Err(S3Error::Transport(other.to_string())),
        }
    }
}

/// Convert a UNIX timestamp to a civil date/time `(y, m, d, h, mi, s)`.
///
/// Uses Howard Hinnant's `civil_from_days` algorithm; no external crate.
fn civil_from_unix(secs: u64) -> (u64, u64, u64, u64, u64, u64) {
    let days = (secs / 86_400) as i64;
    let secs_of_day = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // day of era, [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // year of era, [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // day of year, [0, 365]
    let mp = (5 * doy + 2) / 153; // month position, [0, 11] with March = 0
    let d = doy - (153 * mp + 2) / 5 + 1; // day of month, [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // month, [1, 12]
    let y = if m <= 2 { y + 1 } else { y };
    (
        y as u64,
        m,
        d,
        secs_of_day / 3600,
        (secs_of_day / 60) % 60,
        secs_of_day % 60,
    )
}

/// An [`S3Remote`] that talks to a bucket through an injectable
/// [`HttpTransport`].
///
/// Implements [`RemoteStore`] by mapping each [`Digest`] to an object key
/// via [`key_for_digest`] and delegating to the transport. The push/pull
/// algorithms and their report semantics come from `arcana_storage::sync`;
/// this type only adapts the bucket.
pub struct S3Remote<T: HttpTransport> {
    config: S3Config,
    transport: T,
    prefix: Option<ProjectPrefix>,
    resume: Option<PathBuf>,
    download_lock: Mutex<()>,
}

impl<T: HttpTransport> S3Remote<T> {
    /// Open the legacy bucket-root namespace. New projects should use [`Self::for_project`].
    pub fn new(config: S3Config, transport: T) -> Self {
        Self {
            config,
            transport,
            prefix: None,
            resume: None,
            download_lock: Mutex::new(()),
        }
    }

    /// Open a project namespace without changing asset identity or Git history.
    pub fn for_project(config: S3Config, transport: T, prefix: ProjectPrefix) -> Self {
        let mut remote = Self::new(config, transport);
        remote.prefix = Some(prefix);
        remote
    }

    /// Keep completed ranges on disk to resume a sized download after restart.
    /// Use a private directory owned by the local user, and one downloader at a time
    /// per directory. An interrupted range is retried from its start.
    pub fn with_download_resume(mut self, directory: impl Into<PathBuf>) -> Self {
        self.resume = Some(directory.into());
        self
    }

    fn object_key(&self, digest: &Digest) -> Result<String, SyncError> {
        if !Digest::is_valid_hex(&digest.0) {
            return Err(SyncError::Transport("invalid SHA-256 digest".into()));
        }
        let key = key_for_digest(digest);
        Ok(match &self.prefix {
            Some(prefix) => format!("{}/{key}", prefix.as_str()),
            None => key,
        })
    }

    fn download_ranges(
        &self,
        digest: &Digest,
        key: &str,
        byte_count: u64,
        root: &std::path::Path,
    ) -> Result<Vec<u8>, SyncError> {
        const RANGE_BYTES: u64 = 4 * 1024 * 1024;
        let _lock = self
            .download_lock
            .lock()
            .map_err(|_| SyncError::Transport("download checkpoint lock poisoned".into()))?;
        let profile_key = self.config.object_url(key);
        let path = root.join(format!("{}.part", Digest::of(profile_key.as_bytes())));
        let io_error = |error: std::io::Error| SyncError::Transport(error.to_string());
        fs::create_dir_all(root).map_err(io_error)?;
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(io_error)?;
        let mut start = file.metadata().map_err(io_error)?.len();
        if start > byte_count || (start != byte_count && start % RANGE_BYTES != 0) {
            start = start.min(byte_count) / RANGE_BYTES * RANGE_BYTES;
            file.set_len(start).map_err(io_error)?;
        }
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(start)).map_err(io_error)?;
        while start < byte_count {
            let end = start.saturating_add(RANGE_BYTES).min(byte_count) - 1;
            let Some(bytes) = self.transport.get_range(key, start, end, byte_count)? else {
                drop(file);
                fs::remove_file(path).map_err(io_error)?;
                return self.get(digest);
            };
            if bytes.len() as u64 != end - start + 1 {
                return Err(SyncError::Transport("incomplete range body".into()));
            }
            file.write_all(&bytes).map_err(io_error)?;
            file.sync_data().map_err(io_error)?;
            start = end + 1;
        }
        file.rewind().map_err(io_error)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(io_error)?;
        drop(file);
        fs::remove_file(path).map_err(io_error)?;
        let actual = Digest::of(&bytes);
        if &actual != digest {
            return Err(SyncError::DigestMismatch {
                expected: digest.to_string(),
                actual: actual.to_string(),
            });
        }
        Ok(bytes)
    }

    /// The configuration this remote was built with.
    pub fn config(&self) -> &S3Config {
        &self.config
    }
}

impl<T: HttpTransport> RemoteStore for S3Remote<T> {
    fn put(&self, digest: &Digest, bytes: &[u8]) -> Result<(), SyncError> {
        let key = self.object_key(digest)?;
        self.transport.put(&key, bytes).map_err(SyncError::from)
    }

    /// Download the object for `digest`.
    ///
    /// The returned bytes are **not** re-hashed here: `pull_missing` in
    /// `arcana_storage::sync` verifies the digest after downloading, which
    /// keeps verification in one place and lets the report distinguish
    /// `DigestMismatch` from transport failures.
    fn get(&self, digest: &Digest) -> Result<Vec<u8>, SyncError> {
        let key = self.object_key(digest)?;
        self.transport.get(&key).map_err(SyncError::from)
    }

    fn contains(&self, digest: &Digest) -> bool {
        self.probe(digest).unwrap_or(false)
    }

    fn probe(&self, digest: &Digest) -> Result<bool, SyncError> {
        let key = self.object_key(digest)?;
        self.transport.head(&key).map_err(SyncError::from)
    }

    fn get_sized(&self, digest: &Digest, byte_count: u64) -> Result<Vec<u8>, SyncError> {
        match &self.resume {
            Some(root) if byte_count > 0 => {
                self.download_ranges(digest, &self.object_key(digest)?, byte_count, root)
            }
            _ => self.get(digest),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalStore;
    use arcana_storage::sync::{pull_missing, push_missing, SyncStage};
    use arcana_storage::{Digest, ObjectStore};
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    /// In-memory [`HttpTransport`] for network-free tests.
    struct MockTransport {
        objects: Mutex<HashMap<String, Vec<u8>>>,
        /// When `Some(key)`, `put` on that key fails with a transport error.
        fail_put_on: Option<String>,
        /// When `Some(key)`, `get` on that key returns different bytes.
        corrupt_get_for: Option<String>,
    }

    impl MockTransport {
        fn new() -> Self {
            Self {
                objects: Mutex::new(HashMap::new()),
                fail_put_on: None,
                corrupt_get_for: None,
            }
        }

        fn insert(&self, key: &str, bytes: Vec<u8>) {
            self.objects.lock().unwrap().insert(key.to_string(), bytes);
        }

        fn keys(&self) -> Vec<String> {
            self.objects.lock().unwrap().keys().cloned().collect()
        }
    }

    /// Shared-mock handle so tests can inspect keys after the transport has
    /// been moved into an [`S3Remote`].
    impl HttpTransport for Arc<MockTransport> {
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), S3Error> {
            self.as_ref().put(key, bytes)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, S3Error> {
            self.as_ref().get(key)
        }
        fn head(&self, key: &str) -> Result<bool, S3Error> {
            self.as_ref().head(key)
        }
    }

    impl HttpTransport for MockTransport {
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), S3Error> {
            if self.fail_put_on.as_deref() == Some(key) {
                return Err(S3Error::Transport("connection reset".to_string()));
            }
            self.insert(key, bytes.to_vec());
            Ok(())
        }

        fn get(&self, key: &str) -> Result<Vec<u8>, S3Error> {
            let objects = self.objects.lock().unwrap();
            match objects.get(key) {
                Some(bytes) => {
                    if self.corrupt_get_for.as_deref() == Some(key) {
                        let mut corrupt = bytes.clone();
                        corrupt.push(0);
                        Ok(corrupt)
                    } else {
                        Ok(bytes.clone())
                    }
                }
                None => Err(S3Error::NotFound(key.to_string())),
            }
        }

        fn head(&self, key: &str) -> Result<bool, S3Error> {
            Ok(self.objects.lock().unwrap().contains_key(key))
        }
    }

    fn test_config() -> S3Config {
        S3Config {
            endpoint: "https://s3.example.com".to_string(),
            bucket: "arcana-test".to_string(),
            region: "us-east-1".to_string(),
            access_key: "AKIAEXAMPLE".to_string(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
        }
    }

    /// A fresh temp directory for a [`LocalStore`], named
    /// `arcana-s3-<pid>-<nanos>-<tag>`; callers remove it when done.
    fn temp_local_store(tag: &str) -> (LocalStore, PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "arcana-s3-{}-{}-{}",
            std::process::id(),
            nanos,
            tag
        ));
        std::fs::create_dir_all(&dir).unwrap();
        (LocalStore::new(&dir), dir)
    }

    /// Store `bytes` in a fresh temp LocalStore, returning (store, dir, digest).
    fn store_in_temp(tag: &str, bytes: &[u8]) -> (LocalStore, PathBuf, Digest) {
        let (local, dir) = temp_local_store(tag);
        let digest = local.put(bytes, None).unwrap();
        (local, dir, digest)
    }

    #[test]
    fn interrupted_upload_is_not_success() {
        let (local, local_dir, digest) =
            store_in_temp("interrupted", b"interrupted upload payload");
        let key = key_for_digest(&digest);

        let mut mock = MockTransport::new();
        mock.fail_put_on = Some(key);
        let remote = S3Remote::new(test_config(), mock);

        let report = push_missing(&local, &remote, std::slice::from_ref(&digest));
        assert!(!report.success());
        assert!(report.uploaded.is_empty());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].stage, SyncStage::Upload);
        assert_eq!(report.failures[0].digest, digest);
        assert!(report.failures[0].message.contains("connection reset"));

        std::fs::remove_dir_all(&local_dir).unwrap();
    }

    #[test]
    fn corrupt_download_fails() {
        let (_, _, digest) = store_in_temp("corrupt-digest", b"corrupt download payload");
        let key = key_for_digest(&digest);

        let mock = MockTransport::new();
        // The remote holds the right key but the wrong bytes.
        mock.insert(&key, b"not the real payload".to_vec());
        let remote = S3Remote::new(test_config(), mock);

        let (local, local_dir) = temp_local_store("corrupt");
        let report = pull_missing(&local, &remote, std::slice::from_ref(&digest));

        assert!(!report.success());
        assert!(report.downloaded.is_empty());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].stage, SyncStage::Download);
        assert!(report.failures[0].message.contains("digest mismatch"));
        // The failed transfer never produced a successful local object.
        assert!(!local.contains(&digest));

        std::fs::remove_dir_all(&local_dir).unwrap();
    }

    #[test]
    fn missing_object_reports_not_found() {
        let digest = Digest::of(b"missing object payload");

        let mock = MockTransport::new();
        let remote = S3Remote::new(test_config(), mock);

        let (local, local_dir) = temp_local_store("missing");
        let report = pull_missing(&local, &remote, &[digest]);

        assert!(!report.success());
        assert!(report.downloaded.is_empty());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].stage, SyncStage::Download);
        assert!(report.failures[0].message.contains("not found"));

        std::fs::remove_dir_all(&local_dir).unwrap();
    }

    #[test]
    fn roundtrip_push_then_pull() {
        let payloads: Vec<Vec<u8>> = (0..3)
            .map(|i| format!("roundtrip payload {i}").into_bytes())
            .collect();
        let digests: Vec<Digest> = payloads.iter().map(|p| Digest::of(p)).collect();

        let (source, source_dir) = temp_local_store("source");
        for (digest, payload) in digests.iter().zip(&payloads) {
            let stored = source.put(payload, None).unwrap();
            assert_eq!(&stored, digest);
        }

        let mock = Arc::new(MockTransport::new());
        let remote = S3Remote::new(test_config(), Arc::clone(&mock));

        let push_report = push_missing(&source, &remote, &digests);
        assert!(push_report.success(), "{:?}", push_report.failures);
        assert_eq!(push_report.uploaded.len(), digests.len());

        // The remote holds exactly the key_for_digest outputs, in the
        // sharded layout.
        let actual_keys = mock.keys();
        let mut expected_keys: Vec<String> = digests.iter().map(key_for_digest).collect();
        expected_keys.sort();
        let mut sorted_actual = actual_keys.clone();
        sorted_actual.sort();
        assert_eq!(sorted_actual, expected_keys);
        for digest in &digests {
            let key = key_for_digest(digest);
            assert!(actual_keys.contains(&key), "remote missing {key}");
            assert_eq!(
                key,
                format!("objects/sha256/{}/{}", &digest.0[..2], digest.0)
            );
        }

        let (target, target_dir) = temp_local_store("target");
        let pull_report = pull_missing(&target, &remote, &digests);
        assert!(pull_report.success(), "{:?}", pull_report.failures);
        assert_eq!(pull_report.downloaded.len(), digests.len());

        for (digest, payload) in digests.iter().zip(&payloads) {
            let target_bytes = target.get(digest).unwrap();
            assert_eq!(&target_bytes, payload);
        }

        std::fs::remove_dir_all(&source_dir).unwrap();
        std::fs::remove_dir_all(&target_dir).unwrap();
    }

    #[test]
    fn sigv4_signing_is_deterministic_and_key_dependent() {
        let config = test_config();
        let key = "objects/sha256/ab/abcd1234";
        let body = b"payload bytes";
        let now = "20261221T000000Z";
        let date_scope = "20261221";

        let sig1 = sign_request(&config, "PUT", key, body, now, date_scope);
        let sig2 = sign_request(&config, "PUT", key, body, now, date_scope);
        assert_eq!(sig1, sig2, "signing must be deterministic");
        assert_eq!(sig1.len(), 64, "signature must be 64 hex chars");
        assert!(sig1.chars().all(|c| c.is_ascii_hexdigit()));

        // A different secret key produces a different signature.
        let mut other_config = config.clone();
        other_config.secret_key = "another-secret-key".to_string();
        let sig3 = sign_request(&other_config, "PUT", key, body, now, date_scope);
        assert_ne!(sig1, sig3);

        // Different method, key or body also change the signature.
        assert_ne!(
            sig1,
            sign_request(&config, "GET", key, body, now, date_scope)
        );
        assert_ne!(
            sig1,
            sign_request(
                &config,
                "PUT",
                "objects/sha256/ef/ffff",
                body,
                now,
                date_scope
            )
        );
        assert_ne!(
            sig1,
            sign_request(&config, "PUT", key, b"other bytes", now, date_scope)
        );
    }

    #[test]
    fn config_url_building() {
        let mut config = test_config();
        config.endpoint = "https://s3.example.com".to_string();
        assert_eq!(
            config.object_url("objects/sha256/ab/abcd"),
            "https://s3.example.com/arcana-test/objects/sha256/ab/abcd"
        );

        // A trailing slash on the endpoint is normalized away.
        config.endpoint = "https://s3.example.com/".to_string();
        assert_eq!(
            config.object_url("objects/sha256/ab/abcd"),
            "https://s3.example.com/arcana-test/objects/sha256/ab/abcd"
        );

        config.endpoint = "http://localhost:9000".to_string();
        assert_eq!(
            config.object_url("k"),
            "http://localhost:9000/arcana-test/k"
        );
    }

    #[test]
    fn ureq_transport_constructs() {
        // The real transport only needs to construct; tests never hit the
        // network.
        let transport = UreqTransport::new(test_config());
        // Sanity: the signing path used by the transport is deterministic.
        let now = "20261221T000000Z";
        let sig = sign_request(&transport.config, "HEAD", "k", &[], now, "20261221");
        assert_eq!(sig.len(), 64);
    }

    #[test]
    fn civil_date_matches_known_timestamp() {
        // Verify via a known point: 2000-01-01T00:00:00Z == 946684800.
        assert_eq!(civil_from_unix(946_684_800), (2000, 1, 1, 0, 0, 0));
        // And 2026-12-21T00:00:00Z: day 20808 since the epoch (1970-01-01).
        assert_eq!(civil_from_unix(20_808 * 86_400), (2026, 12, 21, 0, 0, 0));
        // A mid-day timestamp keeps the time-of-day components:
        // 946684800 + 46861s == 13:01:01 on 2000-01-01.
        assert_eq!(
            civil_from_unix(946_684_800 + 46_861),
            (2000, 1, 1, 13, 1, 1)
        );
    }
}
