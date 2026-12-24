//! Sealed network origins (compliance phase P1; pure post-quantum format v4).
//!
//! A confirmed letter, a submitted reply and a passage comment each get one
//! origin record, written in the same storage transaction as the letter,
//! reply or comment. The origin is sealed with `hz-seal` (format
//! `46hz-origin-v4`): signed with the server's FIPS 204 `ML-DSA-87` signing
//! key and encrypted to the representative's pure post-quantum key(s)
//! (FIPS 203 `ML-KEM-1024`, bound by FIPS 205 `SLH-DSA-SHAKE-256s`, made
//! by `hz-unseal` on the offline key PC), so this server cannot read it back.
//! Sealed: the client address, its source port, the User-Agent, the device
//! model and OS the client reported ([`crate::device`]) and the address and port the
//! request arrived at ([`crate::client_ip::ClientIp::server`]). Only coarse
//! fields are kept in clear: the client kind, the OS family, the seal state,
//! fingerprints and the SHA-256 of the stored text. The network (ASN) of the
//! address is neither looked up here nor kept anywhere (schema 15): only the
//! live /diagnosis self-echo shows it.
//!
//! Collecting never fails a submission: without keys the record is
//! `NO_KEY` (development only; production refuses to start without keys),
//! without a known address `NO_ADDRESS`, and a seal error `FAILED`. Nothing
//! here logs the address, the User-Agent, the reported model or OS, or a seal
//! error's text.
//!
//! The single narrow exception for returning these values in clear is
//! `GET /api/v1/diagnosis` ([`crate::routes::diagnosis`]): it shares
//! [`build_origin_secret`] with [`collect`] and echoes the requester's own
//! values back to them alone (`Cache-Control: no-store`); nothing is ever
//! stored, logged, traced, or shown to staff.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use axum::http::{HeaderMap, header};
use chrono::{DateTime, Utc};
use hz_core::{OriginTargetType, RawSealState, SealState, new_id};
use hz_seal::{
    CopyComment, CopyReply, CopyReportReason, OriginBinding, OriginKind, OriginSecret, SealError,
    SealKeys, SealSigner, SealedCopy, SealedOrigin, SealedRaw, SealedText, ServerEndpoint,
};
use hz_storage::{
    BuildBundleFn, BundleDraft, NewOriginRecord, RawSealData, SealCopyFactory, SealCopyFn,
    SealedCopyInput, SealedCopyPayload, SealedTextValue, SessionClient,
};
use ring::digest::{SHA256, digest};

use crate::client_ip::ClientIp;

/// The keys origins are sealed with: the representative's public key(s) and
/// the server's own signing key (which opens nothing).
pub struct OriginSeal {
    keys: SealKeys,
    signer: SealSigner,
}

impl std::fmt::Debug for OriginSeal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OriginSeal")
            .field("signer", &self.signer.fingerprint())
            .field("recipients", &self.recipient_fingerprints())
            .finish()
    }
}

impl OriginSeal {
    /// Pairs checked keys and proves they work together with a trial seal
    /// (which also refuses a signer that is one of the recipients).
    pub fn new(keys: SealKeys, signer: SealSigner) -> Result<Self, SealError> {
        let seal = Self { keys, signer };
        seal.keys
            .seal(&SealedOrigin::sample(trial_time()), &seal.signer)?;
        Ok(seal)
    }

    /// Reads the signing key file and the one or two public key files.
    ///
    /// A representative's key whose only fault is its expiry is accepted
    /// ([`SealKeys::load_accepting_expired`]): the server seals to it at run
    /// time anyway, and refusing it here would keep the server down after its
    /// next restart until the representative extends the key. Callers report
    /// [`hz_seal::Recipient::is_expired`] as an error-level problem.
    pub fn load(
        signing_key: &Path,
        public_keys: &[PathBuf],
        now: SystemTime,
    ) -> Result<Self, SealError> {
        let signer = SealSigner::load(signing_key)?;
        let keys = SealKeys::load_accepting_expired(public_keys, now)?;
        Self::new(keys, signer)
    }

    /// [`Self::load`] for a key going into service (`service install`): an
    /// expired representative's key is refused, as `hz-unseal key-check`
    /// does. Nothing was sealed to it yet, so there is no reason to accept
    /// it, and its secret half may be long gone.
    pub fn load_new(
        signing_key: &Path,
        public_keys: &[PathBuf],
        now: SystemTime,
    ) -> Result<Self, SealError> {
        let signer = SealSigner::load(signing_key)?;
        let keys = SealKeys::load(public_keys, now)?;
        Self::new(keys, signer)
    }

    pub fn signer_fingerprint(&self) -> &str {
        self.signer.fingerprint()
    }

    /// Primary-key fingerprints of the recipients, in the order given.
    pub fn recipient_fingerprints(&self) -> Vec<String> {
        self.keys
            .recipients()
            .map(|r| r.fingerprint.clone())
            .collect()
    }

    pub fn keys(&self) -> &SealKeys {
        &self.keys
    }

    fn seal(&self, record: &SealedOrigin) -> Result<String, SealError> {
        self.keys.seal(record, &self.signer)
    }

    /// Seals a troubling deleted-letter backup copy (`46hz-copy-v4`) with the
    /// server's signing key and the representative's recipient public key(s).
    pub fn seal_copy(&self, copy: &SealedCopy) -> Result<String, SealError> {
        self.keys.seal_copy(copy, &self.signer)
    }

    /// Seals the text of a letter, reply or comment for a bundle
    /// (`46hz-text-v3`), like an origin record: signed by the server and
    /// encrypted to the representative's key(s).
    pub fn seal_text(&self, text: &SealedText) -> Result<String, SealError> {
        self.keys.seal_text(text, &self.signer)
    }

    /// Seals the unmasked original text of a letter, reply or passage comment
    /// at submission time (`46hz-raw-v1`): signed by the server and encrypted
    /// to the representative's pure post-quantum key(s). Opens nothing.
    pub fn seal_raw(&self, raw: &SealedRaw) -> Result<String, SealError> {
        self.keys.seal_raw(raw, &self.signer)
    }

    /// A detached signature of the server signing key over `data` (the clear
    /// manifest of a bundle). It proves the server made it and opens nothing.
    pub fn sign_detached(&self, data: &[u8]) -> Result<String, SealError> {
        self.signer.sign_detached(data)
    }

    /// Logs every representative's key that has expired (error) or expires
    /// within [`hz_seal::EXPIRY_WARNING_DAYS`] (warning) at `now`, and
    /// returns how many there are.
    pub fn log_key_expiry(&self, now: SystemTime) -> usize {
        let mut attention = 0;
        for recipient in self.keys.recipients() {
            let expires = recipient
                .expires_at
                .map(|at| at.format("%Y-%m-%d").to_string());
            let expires = expires.as_deref().unwrap_or("never");
            if recipient.is_expired(now) {
                attention += 1;
                tracing::error!(
                    fingerprint = %recipient.fingerprint,
                    expired = expires,
                    "an origin seal key has expired: origins are still sealed to it (hz-unseal opens them), but the representative must make a new key with hz-unseal and switch HZ_SEAL_PUBLIC_KEYS"
                );
            } else if recipient.expires_within(now) {
                attention += 1;
                tracing::warn!(
                    fingerprint = %recipient.fingerprint,
                    expires,
                    "an origin seal key expires soon: make a new key with hz-unseal and switch HZ_SEAL_PUBLIC_KEYS"
                );
            }
        }
        attention
    }
}

/// While the server runs: [`OriginSeal::log_key_expiry`] once a day, so a key
/// that runs out during a long uptime is in the logs before a restart (the
/// start logs it too). Returns when `stop` turns true.
pub async fn watch_key_expiry(seal: Arc<OriginSeal>, mut stop: tokio::sync::watch::Receiver<bool>) {
    let mut daily = tokio::time::interval(std::time::Duration::from_secs(24 * 60 * 60));
    daily.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The first tick is immediate, and the start has just logged the keys.
    daily.tick().await;
    loop {
        tokio::select! {
            _ = daily.tick() => {}
            _ = stop.wait_for(|stopped| *stopped) => return,
        }
        seal.log_key_expiry(SystemTime::now());
    }
}

fn seal_copy_input(seal: &OriginSeal, input: SealedCopyInput) -> Result<SealedCopyPayload, ()> {
    let mut report_reasons = Vec::with_capacity(input.report_reasons.len());
    for report in input.report_reasons {
        report_reasons.push(
            CopyReportReason::new(report.reply_id, report.reason, report.reported_at)
                .map_err(|_| ())?,
        );
    }
    // What a preservation request covers of the thread goes into the same
    // copy: left out, a held reply or comment would be deleted without one.
    let mut replies = Vec::with_capacity(input.replies.len());
    for reply in input.replies {
        replies.push(
            CopyReply::new(
                reply.reply_id,
                reply.raw_text,
                reply.coached_text,
                reply.created_at,
            )
            .map(|r| r.with_raw_sealed(reply.raw_sealed))
            .map_err(|_| ())?,
        );
    }
    let mut comments = Vec::with_capacity(input.comments.len());
    for comment in input.comments {
        comments.push(
            CopyComment::new(
                comment.comment_id,
                comment.selected_text,
                comment.content,
                comment.created_at,
            )
            .map(|c| c.with_raw_sealed(comment.raw_sealed))
            .map_err(|_| ())?,
        );
    }
    let raw_sealed_col = input.raw_sealed.clone();
    let copy = SealedCopy::new(
        input.item_id,
        input.letter_id,
        input.troubling_since,
        input.troubling_reason,
        input.raw_text,
        input.processed_text,
        report_reasons,
    )
    .and_then(|copy| copy.with_thread(replies, comments))
    .and_then(|copy| copy.with_raw_seals(input.raw_sealed, input.edit_sealed))
    .map_err(|_| ())?;
    let content_sha256 = copy.binding.content_sha256.clone();
    let sealed = seal.seal_copy(&copy).map_err(|_| ())?;
    Ok(SealedCopyPayload {
        sealed,
        seal_signer: Some(seal.signer_fingerprint().to_owned()),
        seal_recipients: seal.recipient_fingerprints(),
        content_sha256,
        raw_sealed: raw_sealed_col,
    })
}

/// Builds the sealing callback passed to [`hz_storage::StorageEngine::delete_letter_with_seal`].
/// Returns `None` when no seal keys are configured (development only); on a
/// seal error it logs a warning without plaintext and returns `Ok(None)` so
/// deletion proceeds cleanly without persisting an unsealed copy.
pub fn build_seal_copy_fn(seal: Option<Arc<OriginSeal>>) -> Option<SealCopyFn> {
    let seal = seal?;
    Some(Box::new(move |input: SealedCopyInput| {
        let item_id = input.item_id.clone();
        let letter_id = input.letter_id.clone();
        let sealed = match seal_copy_input(&seal, input) {
            Ok(payload) => Some(payload),
            Err(()) => {
                // Never log plaintext letter content or error strings derived from it.
                // Storage logs what follows: an author's deletion goes on without the
                // copy, the purge daemon keeps the letter for a later pass.
                tracing::warn!(
                    item_id = %item_id,
                    letter_id = %letter_id,
                    "sealing the copy of a deleted letter failed"
                );
                None
            }
        };
        Ok(sealed)
    }))
}

/// [`build_seal_copy_fn`] for a deletion of many letters: a fresh callback for
/// each. `None` when no seal keys are configured (development only).
pub fn seal_copy_factory(seal: Option<Arc<OriginSeal>>) -> Option<SealCopyFactory> {
    let seal = seal?;
    Some(Arc::new(move || build_seal_copy_fn(Some(seal.clone()))))
}

fn origin_kind(target_type: OriginTargetType) -> OriginKind {
    match target_type {
        OriginTargetType::Letter => OriginKind::Letter,
        OriginTargetType::Reply => OriginKind::Reply,
        OriginTargetType::Comment => OriginKind::Comment,
    }
}

/// Builds the callback [`hz_storage::StorageEngine::export_disclosure`] calls
/// inside its write transaction (plan P9): it seals the text of every named
/// letter, reply or comment that still exists (`46hz-text-v3`, signed by the
/// server and encrypted to the representative's key(s)), leaves the sealed
/// values the database already holds exactly as they are, and signs the clear
/// manifest. Nothing is opened here, and nothing can be: the server holds no
/// key that opens a seal.
///
/// Without seal keys (development only) nothing is exported: the callback
/// answers an error and storage records nothing. Its error texts name an item
/// id at most, never a text, an address or a key.
pub fn build_bundle_fn(seal: Option<Arc<OriginSeal>>) -> BuildBundleFn {
    Box::new(move |draft: BundleDraft| {
        let Some(seal) = seal else {
            return Err("no seal keys are configured: nothing can be sealed or signed".to_owned());
        };
        let mut sealed_texts = Vec::with_capacity(draft.texts.len());
        for text in &draft.texts {
            let sealed = SealedText::new(
                text.item_id.clone(),
                origin_kind(text.target_type),
                text.target_id.clone(),
                draft.created_at,
                text.text.clone(),
                text.processed_text.clone(),
                text.selected_text.clone(),
            )
            .and_then(|sealed| seal.seal_text(&sealed))
            // The seal error is not passed on: it may describe the record.
            .map_err(|_| format!("the text of item {} could not be sealed", text.item_id))?;
            sealed_texts.push(SealedTextValue {
                item_id: text.item_id.clone(),
                sealed,
            });
        }
        let recipients = seal.recipient_fingerprints();
        let signer = seal.signer_fingerprint().to_owned();
        draft.into_bundle(sealed_texts, Some(&signer), &recipients, |manifest| {
            seal.sign_detached(manifest)
                .map(Some)
                .map_err(|_| "the manifest could not be signed".to_owned())
        })
    })
}

/// A fixed whole-second time for the start-up trial seal.
fn trial_time() -> DateTime<Utc> {
    DateTime::from_timestamp(1_767_225_600, 0).unwrap_or_default()
}

/// `now` cut to whole seconds: the sealed binding carries whole seconds, and
/// the stored row must equal it.
pub fn whole_seconds(now: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp(now.timestamp(), 0).unwrap_or(now)
}

/// What one origin record is collected for.
#[derive(Debug, Clone, Copy)]
pub struct OriginTarget<'a> {
    pub kind: OriginTargetType,
    /// Id of the letter, reply or comment.
    pub id: &'a str,
    /// The author of the letter or comment, or the responder of the reply.
    pub user_id: &'a str,
    /// The client kind of the submitting device session.
    pub client: SessionClient,
    /// The text the letter, reply or comment row stores (its SHA-256 is bound into
    /// the seal and kept in clear, so the two can be checked against the row).
    pub text: &'a str,
}

/// The client kind an origin record is stamped with: the device session's,
/// except that a session the Windows app opened while it still said `maui`
/// is recorded as `winui` once the app says so (the session row keeps
/// `maui`; client kinds are self-reported either way).
pub fn submission_client(session: SessionClient, headers: &HeaderMap) -> SessionClient {
    match (session, crate::auth::session_client(headers)) {
        (SessionClient::Maui, SessionClient::Winui) => SessionClient::Winui,
        (client, _) => client,
    }
}

/// Builds the [`OriginSecret`] that a submission from `client_ip` and
/// `headers` would seal, or `None` when no client address is known. Shared
/// by [`collect`] and `GET /api/v1/diagnosis` so echoed and sealed values
/// never diverge.
pub fn build_origin_secret(client_ip: &ClientIp, headers: &HeaderMap) -> Option<OriginSecret> {
    let ip = client_ip.ip?;
    let user_agent = headers
        .get(header::USER_AGENT)
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    let device = crate::device::from_headers(headers);
    let secret = OriginSecret::new(ip, client_ip.port, user_agent.as_deref())
        .with_reported_device(device.model.as_deref(), device.os.as_deref())
        .with_server(
            client_ip
                .server
                .map(|server| ServerEndpoint::new(server.ip, server.port)),
        );
    Some(secret)
}

/// Builds the origin record for `target`. Never fails: see the module doc.
pub fn collect(
    seal: Option<&OriginSeal>,
    client_ip: &ClientIp,
    headers: &HeaderMap,
    target: OriginTarget<'_>,
    now: DateTime<Utc>,
) -> NewOriginRecord {
    let collected_at = whole_seconds(now);
    let record_id = new_id();
    let body_sha256: [u8; 32] = digest(&SHA256, target.text.as_bytes())
        .as_ref()
        .try_into()
        .unwrap_or([0; 32]);
    let device = crate::device::from_headers(headers);

    let mut record = NewOriginRecord {
        id: record_id.clone(),
        user_id: target.user_id.to_owned(),
        collected_at,
        client: target.client,
        // The family only: the exact model and OS go into the seal below.
        os_family: device.os_family,
        seal_state: SealState::NoKey,
        sealed: None,
        seal_signer: None,
        seal_recipients: Vec::new(),
        content_sha256: hex(&body_sha256),
    };
    let Some(seal) = seal else {
        return record;
    };
    let Some(secret) = build_origin_secret(client_ip, headers) else {
        record.seal_state = SealState::NoAddress;
        return record;
    };
    let kind = origin_kind(target.kind);
    let sealed = OriginBinding::new(record_id, kind, target.id, collected_at, body_sha256)
        .map(|binding| SealedOrigin::new(binding, secret))
        .and_then(|origin| seal.seal(&origin));
    match sealed {
        Ok(armored) => {
            record.seal_state = SealState::Sealed;
            record.sealed = Some(armored);
            record.seal_signer = Some(seal.signer_fingerprint().to_owned());
            record.seal_recipients = seal.recipient_fingerprints();
        }
        Err(_) => {
            // The error is not logged: it may describe the record.
            tracing::warn!(
                kind = target.kind.as_str(),
                "origin seal failed; stored as FAILED"
            );
            record.seal_state = SealState::Failed;
        }
    }
    record
}

/// Seals the unmasked original text of a letter, reply or passage comment at
/// receipt time (`46hz-raw-v1`). Never fails a submission: without keys it
/// returns `NO_KEY`, and on a seal error it logs a zero-PII warning and
/// returns `FAILED`.
pub fn seal_raw_text(
    seal: Option<&OriginSeal>,
    kind: OriginTargetType,
    target_id: &str,
    text: &str,
    processed_text: Option<&str>,
    selected_text: Option<&str>,
    now: DateTime<Utc>,
) -> RawSealData {
    let Some(seal) = seal else {
        return RawSealData::default();
    };
    let sealed_at = whole_seconds(now);
    let sealed = SealedRaw::new(
        origin_kind(kind),
        target_id,
        sealed_at,
        text,
        processed_text.map(str::to_owned),
        selected_text.map(str::to_owned),
    )
    .and_then(|raw| seal.seal_raw(&raw));
    match sealed {
        Ok(armored) => RawSealData {
            state: RawSealState::Sealed,
            sealed: Some(armored),
            signer: Some(seal.signer_fingerprint().to_owned()),
            recipients: seal.recipient_fingerprints(),
        },
        Err(_) => {
            // Never log user text or error strings derived from it.
            tracing::warn!(
                kind = kind.as_str(),
                "raw text seal failed; stored as FAILED"
            );
            RawSealData {
                state: RawSealState::Failed,
                sealed: None,
                signer: None,
                recipients: Vec::new(),
            }
        }
    }
}

/// A signing key written by [`write_signing_key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenSigner {
    pub fingerprint: String,
    /// The public half, for the representative's key PC (`hz-unseal check
    /// --signer`).
    pub public_path: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum SignerFileError {
    #[error("{0} already exists: a key file is never overwritten")]
    AlreadyExists(PathBuf),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Seal(#[from] SealError),
}

/// `<stem>.public.asc` next to the secret key file.
pub fn public_key_path(secret: &Path) -> PathBuf {
    let stem = secret
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "seal-signer".to_owned());
    secret.with_file_name(format!("{stem}.public.asc"))
}

/// `hz-server seal-signing-key`: makes a new server signing key, writes the
/// armored secret key to `path` (private to its owner, SYSTEM and
/// Administrators from the start) and the public half to
/// [`public_key_path`]. Never overwrites either file.
pub fn write_signing_key(path: &Path, label: &str) -> Result<WrittenSigner, SignerFileError> {
    use std::io::Write;

    use hz_platform::private_fs::{Readers, create_private_file};

    let public_path = public_key_path(path);
    for existing in [path, public_path.as_path()] {
        if existing.exists() {
            return Err(SignerFileError::AlreadyExists(existing.to_path_buf()));
        }
    }
    let generated = SealSigner::generate(label)?;
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| SignerFileError::Io { path, source }
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let mut file =
        create_private_file(path, Readers::OwnerAndAdministrators).map_err(|source| {
            if source.kind() == std::io::ErrorKind::AlreadyExists {
                SignerFileError::AlreadyExists(path.to_path_buf())
            } else {
                io(path)(source)
            }
        })?;
    let written = file
        .write_all(generated.secret_armored.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(source) = written {
        // Never leave an empty or partial key file behind.
        let _ = std::fs::remove_file(path);
        return Err(io(path)(source));
    }
    let public = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&public_path)
        .and_then(|mut f| {
            f.write_all(generated.public_armored.as_bytes())?;
            f.sync_all()
        });
    if let Err(source) = public {
        // Keep the pair together: without its public half the key is useless.
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(&public_path);
        return Err(io(&public_path)(source));
    }
    Ok(WrittenSigner {
        fingerprint: generated.fingerprint,
        public_path,
    })
}

/// The git work tree `path` would land in, if any (a key must never be
/// committed).
pub fn enclosing_git_work_tree(path: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(path).ok()?;
    absolute
        .ancestors()
        .skip(1)
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::http::HeaderValue;
    use hz_core::OsFamily;

    use super::*;
    use crate::config::ClientIpMode;

    fn target(text: &str) -> OriginTarget<'_> {
        OriginTarget {
            kind: OriginTargetType::Letter,
            id: "letter1",
            user_id: "user1",
            client: SessionClient::Web,
            text,
        }
    }

    fn client(peer: Option<&str>) -> ClientIp {
        ClientIp::resolve(
            &HeaderMap::new(),
            peer.map(|p| p.parse::<SocketAddr>().unwrap()),
            &crate::client_ip::ClientIpPolicy::behind_local_proxy(ClientIpMode::None),
        )
    }

    #[test]
    fn without_keys_the_record_is_no_key_and_keeps_only_coarse_fields() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::USER_AGENT,
            HeaderValue::from_static("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0"),
        );
        let now = DateTime::from_timestamp(1_767_225_600, 987_000_000).unwrap();
        let record = collect(
            None,
            &client(Some("203.0.113.9:40000")),
            &headers,
            target("본문"),
            now,
        );
        assert_eq!(record.seal_state, SealState::NoKey);
        assert!(record.sealed.is_none() && record.seal_signer.is_none());
        assert!(record.seal_recipients.is_empty());
        assert_eq!(record.collected_at, whole_seconds(now));
        assert_eq!(record.collected_at.timestamp_subsec_nanos(), 0);
        assert_eq!(record.os_family, Some(OsFamily::Windows));
        assert_eq!(record.content_sha256, hz_core::crypto::sha256_hex("본문"));
        assert_eq!(record.user_id, "user1");
        assert_eq!(record.client, SessionClient::Web);
        let printed = format!("{record:?}");
        assert!(!printed.contains("203.0.113.9") && !printed.contains("Chrome"));
    }

    #[test]
    fn an_unknown_user_agent_keeps_no_os_family() {
        let record = collect(
            None,
            &client(None),
            &HeaderMap::new(),
            target("x"),
            Utc::now(),
        );
        assert!(record.os_family.is_none());
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, HeaderValue::from_static("curl/8.0"));
        let record = collect(None, &client(None), &headers, target("x"), Utc::now());
        assert!(record.os_family.is_none());
    }

    #[test]
    fn an_old_windows_session_is_recorded_as_winui_once_the_app_says_so() {
        let mut winui = HeaderMap::new();
        winui.insert("x-hz-client", HeaderValue::from_static("winui"));
        assert_eq!(
            submission_client(SessionClient::Maui, &winui),
            SessionClient::Winui
        );
        // Nothing else changes kind: a request cannot turn a web or Android
        // session into another kind, or a WinUI one back into `maui`.
        let mut maui = HeaderMap::new();
        maui.insert("x-hz-client", HeaderValue::from_static("maui"));
        assert_eq!(
            submission_client(SessionClient::Web, &winui),
            SessionClient::Web
        );
        assert_eq!(
            submission_client(SessionClient::Winui, &maui),
            SessionClient::Winui
        );
        assert_eq!(
            submission_client(SessionClient::Maui, &HeaderMap::new()),
            SessionClient::Maui
        );
    }

    #[test]
    fn only_the_os_family_of_the_reported_device_is_kept_in_clear() {
        let mut headers = HeaderMap::new();
        headers.insert(
            crate::device::MODEL_HEADER,
            HeaderValue::from_static("samsung SM-S918N"),
        );
        headers.insert(
            crate::device::OS_HEADER,
            HeaderValue::from_static("Android 14"),
        );
        let record = collect(
            None,
            &client(Some("203.0.113.9:40000")),
            &headers,
            target("x"),
            Utc::now(),
        );
        assert_eq!(record.os_family, Some(OsFamily::Android));
        // Nothing more exact is in the row, whatever its seal state.
        let printed = format!(
            "{record:?} {:?} {:?}",
            record.content_sha256, record.seal_recipients
        );
        assert!(
            !printed.contains("SM-S918N") && !printed.contains("Android 14"),
            "{printed}"
        );
    }

    #[test]
    fn comments_are_collected_like_letters_and_replies() {
        let record = collect(
            None,
            &client(Some("203.0.113.9:40000")),
            &HeaderMap::new(),
            OriginTarget {
                kind: OriginTargetType::Comment,
                id: "comment1",
                ..target("댓글")
            },
            Utc::now(),
        );
        assert_eq!(record.seal_state, SealState::NoKey);
        assert_eq!(record.content_sha256, hz_core::crypto::sha256_hex("댓글"));
    }

    #[test]
    fn signing_keys_are_written_once_with_their_public_half() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys").join("seal-signer.asc");
        let written = write_signing_key(&path, "test").unwrap();
        assert_eq!(
            written.public_path,
            dir.path().join("keys").join("seal-signer.public.asc")
        );
        let secret = std::fs::read_to_string(&path).unwrap();
        assert!(secret.contains("BEGIN 46HZ SERVER SIGNER SECRET V4"));
        let signer = SealSigner::load(&path).unwrap();
        assert_eq!(signer.fingerprint(), written.fingerprint);
        let public = hz_seal::SignerKey::load(&written.public_path).unwrap();
        assert_eq!(public.fingerprint(), written.fingerprint);
        assert_eq!(
            hz_platform::private_fs::broad_access(&path).unwrap(),
            hz_platform::private_fs::BroadAccess::default(),
            "the secret key is private from the start"
        );
        // Never overwritten: neither the key nor a stray public half.
        assert!(matches!(
            write_signing_key(&path, "again"),
            Err(SignerFileError::AlreadyExists(p)) if p == path
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), secret);
        let other = dir.path().join("keys").join("other.asc");
        std::fs::write(public_key_path(&other), "stale").unwrap();
        assert!(matches!(
            write_signing_key(&other, "x"),
            Err(SignerFileError::AlreadyExists(_))
        ));
        assert!(!other.exists());
        assert_eq!(
            public_key_path(Path::new("key")),
            PathBuf::from("key.public.asc")
        );
    }

    #[test]
    fn whole_seconds_drops_the_fraction() {
        let at = DateTime::from_timestamp(1_767_225_600, 999_999_999).unwrap();
        assert_eq!(
            whole_seconds(at),
            DateTime::from_timestamp(1_767_225_600, 0).unwrap()
        );
    }
}
