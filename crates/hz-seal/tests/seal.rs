//! Sealing: pure post-quantum v4 round trips (`ML-KEM-1024` + `HKDF-SHA-512` +
//! `AES-256-GCM` with full header AAD, signed inside with `ML-DSA-87`), header
//! inspection (`sealed_recipients`), tamper detection (envelope header, KEM
//! ciphertext, wrapped CEK, ciphertext, signature), and size uniformity.

mod common;

use std::time::SystemTime;

use chrono::{TimeZone, Utc};
use hz_seal::format::{ARMOR_SEALED_RECORD, encode_armor};
use hz_seal::{
    ALG_KEM, CopyReportReason, ORIGIN_FORMAT, OriginBinding, OriginKind, OriginSecret,
    SEALED_COPY_FORMAT, SEALED_TEXT_FORMAT, SealError, SealKeys, SealedCopy, SealedOrigin,
    SealedText, ServerEndpoint, SignerKey, parse_sealed_envelope, sealed_recipients,
    verify_unwrapped, verify_unwrapped_copy, verify_unwrapped_text,
};

use common::{decrypt_inner, fixture, fixture_path, generate_key, open, open_verified, signer};

fn record() -> SealedOrigin {
    let at = Utc.with_ymd_and_hms(2026, 11, 24, 8, 30, 0).unwrap();
    SealedOrigin::new(
        OriginBinding::new("rec_7", OriginKind::Letter, "letter_7", at, [7; 32]).unwrap(),
        OriginSecret::new(
            "203.0.113.7".parse().unwrap(),
            Some(50123),
            Some("Mozilla/5.0 (한국어; 中文)"),
        )
        .with_reported_device(Some("samsung SM-S918N"), Some("Android 14"))
        .with_server(Some(ServerEndpoint::new(
            "198.51.100.1".parse().unwrap(),
            Some(443),
        ))),
    )
}

fn comment_record() -> SealedOrigin {
    let mut record = record();
    record.binding.kind = OriginKind::Comment;
    record.binding.target_id = "comment_7".to_owned();
    record
}

#[test]
fn round_trip_with_one_key() {
    let secret = generate_key("one");
    let (signer, generated) = signer();
    let keys = SealKeys::from_armored(&[&secret.public_armored], SystemTime::now()).unwrap();
    let sealed = keys.seal(&record(), &signer).unwrap();
    assert!(
        sealed.starts_with("-----BEGIN 46HZ SEALED RECORD V4-----"),
        "{sealed}"
    );
    for clear in [
        "203.0.113.7",
        "50123",
        "Mozilla",
        "rec_7",
        "letter_7",
        "SM-S918N",
        "Android 14",
        "198.51.100.1",
    ] {
        assert!(!sealed.contains(clear), "{clear} must not appear in clear");
    }
    let opened = open_verified(&sealed, &secret, &generated.public_armored).unwrap();
    let back = SealedOrigin::from_json(&opened).unwrap();
    assert_eq!(back, record());
    assert_eq!(back.format, ORIGIN_FORMAT);

    // One ML-KEM-1024 recipient read without any secret.
    let recipients = sealed_recipients(&sealed).unwrap();
    assert_eq!(recipients.len(), 1);
    assert_eq!(recipients[0].version, 4);
    assert_eq!(recipients[0].algorithm.as_deref(), Some(ALG_KEM));
    assert!(recipients[0].is_post_quantum());
    assert!(recipients[0].is_for(&secret.kem_fpr));
    assert!(recipients[0].is_for(&secret.kem_fpr.to_lowercase()));
    assert!(!recipients[0].is_for(&"0".repeat(64)));
    assert!(!recipients[0].is_wildcard());

    // Fresh randomness every time.
    assert_ne!(keys.seal(&record(), &signer).unwrap(), sealed);
}

#[test]
fn the_three_formats_round_trip_with_one_and_two_keys() {
    let first = generate_key("first");
    let second = generate_key("second");
    let stranger = generate_key("stranger");
    let (signer, generated) = signer();
    let server = SignerKey::from_armored(&generated.public_armored).unwrap();
    let now = Utc::now();
    let copy = SealedCopy::sample(now);
    let text = SealedText::sample(now);

    for keyset in [vec![&first], vec![&first, &second]] {
        let refs: Vec<&str> = keyset.iter().map(|k| k.public_armored.as_str()).collect();
        let keys = SealKeys::from_armored(&refs, SystemTime::now()).unwrap();
        let sealed = [
            (ORIGIN_FORMAT, keys.seal(&record(), &signer).unwrap()),
            (SEALED_COPY_FORMAT, keys.seal_copy(&copy, &signer).unwrap()),
            (SEALED_TEXT_FORMAT, keys.seal_text(&text, &signer).unwrap()),
        ];
        for (format, value) in &sealed {
            let recipients = sealed_recipients(value).unwrap();
            assert_eq!(recipients.len(), keyset.len(), "{format}");
            for (recipient, key) in recipients.iter().zip(&keyset) {
                assert!(recipient.is_post_quantum(), "{format}: {recipient:?}");
                assert!(recipient.is_for(&key.kem_fpr), "{format}");
            }
            for key in &keyset {
                let inner = decrypt_inner(value, key).unwrap();
                let plain = open(value, key).unwrap();
                match *format {
                    ORIGIN_FORMAT => {
                        let verified = verify_unwrapped(&inner, &server).unwrap();
                        assert_eq!(verified.record, record());
                        assert_eq!(*verified.json, plain);
                    }
                    SEALED_COPY_FORMAT => {
                        let verified = verify_unwrapped_copy(&inner, &server).unwrap();
                        assert_eq!(verified.copy, copy);
                        assert_eq!(verified.copy.format, SEALED_COPY_FORMAT);
                    }
                    _ => {
                        let verified = verify_unwrapped_text(&inner, &server).unwrap();
                        assert_eq!(verified.text, text);
                        assert_eq!(verified.text.format, SEALED_TEXT_FORMAT);
                    }
                }
            }
            assert!(open(value, &stranger).is_err(), "{format}");
        }
    }
}

#[test]
fn the_verification_refuses_an_encrypted_or_foreign_message() {
    let secret = generate_key("refusals");
    let (signer, generated) = signer();
    let server = SignerKey::from_armored(&generated.public_armored).unwrap();
    let (_, other) = common::signer();
    let other = SignerKey::from_armored(&other.public_armored).unwrap();
    let keys = SealKeys::from_armored(&[&secret.public_armored], SystemTime::now()).unwrap();
    let sealed = keys.seal(&record(), &signer).unwrap();
    let inner = decrypt_inner(&sealed, &secret).unwrap();

    // Still encrypted: tells the operator to open with hz-unseal or OpenSSL fallback.
    let err = verify_unwrapped(sealed.as_bytes(), &server).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("still encrypted"), "{text}");
    assert!(text.contains("hz-unseal open"), "{text}");
    assert!(text.contains("OpenSSL"), "{text}");

    // Another server key does not verify the decrypted message.
    assert!(matches!(
        verify_unwrapped(&inner, &other),
        Err(SealError::Signature(_))
    ));

    // A record type the message does not hold is refused after the signature.
    assert!(matches!(
        verify_unwrapped_copy(&inner, &server),
        Err(SealError::Format(_))
    ));

    // Debug of a verified record never shows the record's bytes.
    let verified = verify_unwrapped(&inner, &server).unwrap();
    let debug = format!("{verified:?}");
    assert!(debug.contains("bytes redacted"), "{debug}");
    for secret_text in ["203.0.113.7", "SM-S918N", "Mozilla"] {
        assert!(!debug.contains(secret_text), "{debug}");
    }
}

#[test]
fn the_inspector_distinguishes_v4_from_legacy_openpgp() {
    // Legacy OpenPGP sealed record: detected as non-PQ before any passphrase.
    let pgp_msg = "-----BEGIN PGP MESSAGE-----\n\nwcBMAQAAAAAAAA==\n-----END PGP MESSAGE-----\n";
    let recipients = sealed_recipients(pgp_msg).unwrap();
    assert_eq!(recipients.len(), 1);
    assert_eq!(recipients[0].version, 3);
    assert_eq!(recipients[0].algorithm.as_deref(), Some("OpenPGP"));
    assert!(!recipients[0].is_post_quantum());

    // Not a sealed value: a key, garbage, empty string.
    for not_sealed in [fixture("good.asc"), "hello".to_owned(), String::new()] {
        assert!(
            matches!(sealed_recipients(&not_sealed), Err(SealError::Format(_))),
            "{not_sealed:?}"
        );
    }

    let wildcard = hz_seal::SealedRecipient {
        version: 4,
        key_id: Some("0".repeat(64)),
        algorithm: Some(ALG_KEM.to_owned()),
    };
    assert!(wildcard.is_wildcard());
    assert!(!wildcard.is_post_quantum());
    assert!(!wildcard.is_for(&"0".repeat(64)));
}

#[test]
fn the_record_fixture_is_read() {
    let v4 = std::fs::read(fixture_path("origin-v4.json")).unwrap();
    let record = SealedOrigin::from_json(&v4).unwrap();
    assert_eq!(record.format, ORIGIN_FORMAT);
    assert_eq!(record.binding.kind, OriginKind::Comment);
    assert_eq!(record.binding.record_id, "fixture-record-v4");
    assert_eq!(record.binding.target_id, "fixture-comment");
    assert_eq!(record.binding.collected_at, "2026-11-24T12:00:00Z");
    assert_eq!(record.origin.ip.to_string(), "192.0.2.46");
    assert_eq!(record.origin.port, Some(46046));
    assert_eq!(
        record.origin.user_agent.as_deref(),
        Some("hz-seal fixture v4")
    );
    assert_eq!(
        record.origin.reported_device_model.as_deref(),
        Some("hz-seal fixture device")
    );
    assert_eq!(record.origin.reported_os.as_deref(), Some("Fixture OS 4"));
    let server = record.origin.server.unwrap();
    assert_eq!(
        (server.ip.to_string(), server.port),
        ("192.0.2.1".to_owned(), Some(443))
    );
    assert_eq!(
        SealedOrigin::from_json(&record.to_json().unwrap()).unwrap(),
        record
    );

    for old in ["46hz-origin-v1", "46hz-origin-v2", "46hz-origin-v3"] {
        let mut relabelled: serde_json::Value = serde_json::from_slice(&v4).unwrap();
        relabelled["format"] = old.into();
        assert!(
            SealedOrigin::from_json(relabelled.to_string().as_bytes()).is_err(),
            "{old}"
        );
    }
}

#[test]
fn every_kind_round_trips() {
    let secret = generate_key("kinds");
    let (signer, generated) = signer();
    let keys = SealKeys::from_armored(&[&secret.public_armored], SystemTime::now()).unwrap();
    for (record, kind) in [
        (record(), OriginKind::Letter),
        (comment_record(), OriginKind::Comment),
    ] {
        let sealed = keys.seal(&record, &signer).unwrap();
        let opened = open_verified(&sealed, &secret, &generated.public_armored).unwrap();
        let back = SealedOrigin::from_json(&opened).unwrap();
        assert_eq!(back, record);
        assert_eq!(back.format, ORIGIN_FORMAT);
        assert_eq!(back.binding.kind, kind);
    }
    for old in ["46hz-origin-v1", "46hz-origin-v2", "46hz-origin-v3"] {
        let mut stale = record();
        stale.format = old.to_owned();
        assert!(keys.seal(&stale, &signer).is_err(), "{old}");
    }
}

#[test]
fn a_changed_byte_or_header_tamper_is_detected() {
    let secret = generate_key("tamper");
    let (signer, generated) = signer();
    let keys = SealKeys::from_armored(&[&secret.public_armored], SystemTime::now()).unwrap();
    let sealed = keys.seal(&record(), &signer).unwrap();

    // 1. Tampering with recipient list (stripping a second recipient) is caught by envelope AAD.
    let second = generate_key("second");
    let two_keys = SealKeys::from_armored(
        &[&secret.public_armored, &second.public_armored],
        SystemTime::now(),
    )
    .unwrap();
    let two_sealed = two_keys.seal(&record(), &signer).unwrap();
    let mut env = parse_sealed_envelope(&two_sealed).unwrap();
    env.recipients.pop();
    let stripped = encode_armor(ARMOR_SEALED_RECORD, &serde_json::to_vec(&env).unwrap());
    assert!(
        decrypt_inner(&stripped, &secret).is_err(),
        "stripping a recipient must fail envelope AAD check"
    );

    // 2. Flipping a character on sampled base64 lines of the armored envelope is always caught.
    let lines: Vec<&str> = sealed.lines().collect();
    let body: Vec<usize> = (0..lines.len())
        .filter(|&i| !lines[i].is_empty() && !lines[i].starts_with("-----") && lines[i].len() > 8)
        .collect();
    assert!(!body.is_empty());
    // Test first, last, and every 5th line to cover header, KEM ct, wrap, nonce, and ciphertext.
    for (idx, &i) in body.iter().enumerate() {
        if idx != 0 && idx + 1 != body.len() && idx % 5 != 0 {
            continue;
        }
        let mut changed: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        let mut chars: Vec<char> = changed[i].chars().collect();
        let mid = chars.len() / 2;
        chars[mid] = if chars[mid] == 'A' { 'B' } else { 'A' };
        changed[i] = chars.into_iter().collect();
        let tampered = changed.join("\n");
        let result = open_verified(&tampered, &secret, &generated.public_armored);
        assert!(
            result.is_err() || SealedOrigin::from_json(&result.unwrap()).is_err(),
            "a change on line {i} went unnoticed"
        );
    }
}

#[test]
fn sealed_size_does_not_tell_the_contents() {
    let secret = generate_key("size");
    let (signer, _) = signer();
    let keys = SealKeys::from_armored(&[&secret.public_armored], SystemTime::now()).unwrap();
    let at = Utc.with_ymd_and_hms(2026, 11, 24, 8, 30, 0).unwrap();
    let binding = OriginBinding::new("rec_1", OriginKind::Letter, "letter_1", at, [1; 32]).unwrap();
    let sizes: Vec<usize> = [
        ("203.0.113.7", "a".to_owned()),
        ("203.0.113.7", "a".repeat(300)),
        ("2001:db8::1234:5678:9abc", "a".to_owned()),
    ]
    .into_iter()
    .map(|(ip, ua)| {
        let record = SealedOrigin::new(
            binding.clone(),
            OriginSecret::new(ip.parse().unwrap(), Some(1), Some(&ua)),
        );
        let sealed = keys.seal(&record, &signer).unwrap();
        let opened = open(&sealed, &secret).unwrap();
        assert_eq!(opened.len() % hz_seal::PAD_BLOCK, 0);
        assert_eq!(SealedOrigin::from_json(&opened).unwrap(), record);
        sealed.len()
    })
    .collect();
    assert!(
        sizes.iter().all(|&s| s == sizes[0]),
        "sealed sizes differ: {sizes:?}"
    );
}

#[test]
fn control_characters_never_reach_the_seal() {
    let secret = OriginSecret::new(
        "203.0.113.7".parse().unwrap(),
        None,
        Some("Agent\u{1b}[2K/1.0\r\n"),
    );
    assert_eq!(secret.user_agent.as_deref(), Some("Agent[2K/1.0"));
}

#[test]
fn invalid_records_are_not_sealed() {
    let keys = SealKeys::from_armored(&[&fixture("good.asc")], SystemTime::now()).unwrap();
    let (signer, _) = signer();
    let mut record = record();
    record.binding.body_sha256 = "not hex".to_owned();
    assert!(keys.seal(&record, &signer).is_err());
    let mut record = self::record();
    record.format = "other".to_owned();
    assert!(keys.seal(&record, &signer).is_err());
}

#[test]
fn seals_to_the_fixture_keys() {
    let (signer, _) = signer();
    for name in ["good.asc", "second-good.asc"] {
        let keys = SealKeys::from_armored(&[&fixture(name)], SystemTime::now()).unwrap();
        let sealed = keys.seal(&record(), &signer).unwrap();
        assert!(
            sealed.contains("-----END 46HZ SEALED RECORD V4-----"),
            "{name}"
        );
        let recipients = sealed_recipients(&sealed).unwrap();
        assert_eq!(recipients.len(), 1, "{name}");
        assert!(recipients[0].is_post_quantum(), "{name}");
        let encryption = &keys.recipients().next().unwrap().encryption_fingerprint;
        assert!(recipients[0].is_for(encryption), "{name}");
    }
}

#[test]
fn sealed_copy_round_trips_and_detects_tampering() {
    let secret = generate_key("copy-one");
    let second = generate_key("copy-two");
    let other = generate_key("copy-other");
    let (signer, generated) = signer();
    let (_, other_signer) = common::signer();
    let keys = SealKeys::from_armored(
        &[&secret.public_armored, &second.public_armored],
        SystemTime::now(),
    )
    .unwrap();
    let when = Utc.with_ymd_and_hms(2026, 11, 24, 14, 0, 0).unwrap();
    let copy = SealedCopy::new(
        "item_1",
        "letter_1",
        when,
        "LETTER_REJECTED",
        "Private troubling letter 한국어 中文 text",
        Some("Processed text".to_owned()),
        vec![CopyReportReason::new("reply_1", "Abusive advice detail", when).unwrap()],
    )
    .unwrap();
    let sealed = keys.seal_copy(&copy, &signer).unwrap();
    assert!(sealed.starts_with("-----BEGIN 46HZ SEALED RECORD V4-----"));
    for secret_str in [
        "Private troubling letter",
        "Processed text",
        "Abusive advice detail",
        "item_1",
        "letter_1",
    ] {
        assert!(!sealed.contains(secret_str), "{secret_str} leaked");
    }

    for key in [&secret, &second] {
        let opened = open_verified(&sealed, key, &generated.public_armored).unwrap();
        let parsed = SealedCopy::from_json(&opened).unwrap();
        assert_eq!(parsed, copy);
        assert_eq!(parsed.format, SEALED_COPY_FORMAT);
    }
    assert!(open(&sealed, &other).is_err());
    assert!(open_verified(&sealed, &secret, &other_signer.public_armored).is_err());

    let mut opened_bytes = open_verified(&sealed, &secret, &generated.public_armored).unwrap();
    let pos = opened_bytes
        .windows(b"Private".len())
        .position(|w| w == b"Private")
        .unwrap();
    opened_bytes[pos] = b'X';
    assert!(SealedCopy::from_json(&opened_bytes).is_err());
}
