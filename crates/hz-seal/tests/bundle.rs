//! A bundle exported on an authority's paper (`46hz-bundle-v1`), checked the
//! way the representative does it offline: the server's detached ML-DSA-87
//! signature over the manifest, then every opened item against that manifest,
//! then the disclosure documents.

mod common;

use std::time::SystemTime;

use chrono::{DateTime, TimeZone, Utc};
use common::{decrypt_inner, generate_key, open, unsigned_inner};
use hz_core::compliance::{
    BUNDLE_FORMAT, BundleItemEntry, BundleManifest, BundleSealedItem, DisclosureBundle, iso_secs,
};
use hz_core::crypto::sha256_hex;
use hz_core::{DisclosureGround, DisclosureItemKind, OriginTargetType};
use hz_seal::{
    CopyComment, CopyReply, OriginKind, SealError, SealKeys, SealSigner, SealedCopy, SealedOrigin,
    SealedRaw, SealedText, SignerKey, check_bundle, check_bundle_item, check_bundle_item_raw,
    disclosure_documents, opened_file_name, sealed_file_name, sealed_recipients,
};

fn at() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 24, 3, 4, 5).unwrap()
}

struct Fixture {
    secret: common::TestKey,
    signer: SealSigner,
    signer_key: SignerKey,
    manifest: BundleManifest,
    bundle: DisclosureBundle,
    bytes: Vec<u8>,
}

fn fixture() -> Fixture {
    let secret = generate_key("46Hz representative (test)");
    let keys = SealKeys::from_armored(&[&secret.public_armored], SystemTime::now()).unwrap();
    let (signer, generated) = common::signer();
    let signer_key = SignerKey::from_armored(&generated.public_armored).unwrap();

    let origin = SealedOrigin::sample(at());
    let sealed_origin = keys.seal(&origin, &signer).unwrap();
    let copy = SealedCopy::sample(at())
        .with_thread(
            vec![CopyReply::new("reply-held", "held reply", "held coached", at()).unwrap()],
            vec![CopyComment::new("comment-held", "passage", "held comment", at()).unwrap()],
        )
        .unwrap();
    let sealed_copy = keys.seal_copy(&copy, &signer).unwrap();
    let text = SealedText::new(
        "item-text",
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        at(),
        "the text of the named letter",
        Some("its processed text".to_owned()),
        None,
    )
    .unwrap();
    let sealed_text = keys.seal_text(&text, &signer).unwrap();
    let raw = SealedRaw::new(
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        at(),
        "unmasked original draft of the named letter",
        None,
        None,
    )
    .unwrap();
    let sealed_raw = keys.seal_raw(&raw, &signer).unwrap();

    let items = vec![
        BundleItemEntry {
            item_id: "item-origin".into(),
            kind: DisclosureItemKind::Origin,
            target_type: OriginTargetType::Letter,
            target_id: origin.binding.target_id.clone(),
            record_id: origin.binding.record_id.clone(),
            bound_at: origin.binding.collected_at.clone(),
            content_sha256: origin.binding.body_sha256.clone(),
            reason: None,
            sealed_sha256: sha256_hex(sealed_origin.as_bytes()),
            raw_sealed_sha256: None,
            edit_sealed_sha256: None,
        },
        BundleItemEntry {
            item_id: "item-text".into(),
            kind: DisclosureItemKind::Text,
            target_type: OriginTargetType::Letter,
            target_id: origin.binding.target_id.clone(),
            record_id: "item-text".into(),
            bound_at: iso_secs(at()),
            content_sha256: sha256_hex("the text of the named letter"),
            reason: None,
            sealed_sha256: sha256_hex(sealed_text.as_bytes()),
            raw_sealed_sha256: Some(sha256_hex(sealed_raw.as_bytes())),
            edit_sealed_sha256: None,
        },
        BundleItemEntry {
            item_id: "item-copy".into(),
            kind: DisclosureItemKind::SealedCopy,
            target_type: OriginTargetType::Letter,
            target_id: copy.binding.letter_id.clone(),
            record_id: copy.binding.item_id.clone(),
            bound_at: copy.binding.troubling_since.clone(),
            content_sha256: copy.binding.content_sha256.clone(),
            reason: Some(copy.binding.troubling_reason.clone()),
            sealed_sha256: sha256_hex(sealed_copy.as_bytes()),
            raw_sealed_sha256: None,
            edit_sealed_sha256: None,
        },
    ];
    let manifest = BundleManifest {
        format: BUNDLE_FORMAT.into(),
        case_id: "case-1".into(),
        ground: DisclosureGround::Warrant,
        agency: "서울중앙지방법원".into(),
        document_number: "2026-영장-204".into(),
        request_sha256: Some(sha256_hex("scan")),
        period_from: Some("2026-10-01T00:00:00Z".into()),
        period_to: Some("2026-11-30T14:59:59Z".into()),
        created_at: iso_secs(at()),
        staff_login: "representative".into(),
        signer: Some(signer.fingerprint().to_owned()),
        recipients: keys.recipients().map(|r| r.fingerprint.clone()).collect(),
        items,
    };
    let sealed = vec![
        BundleSealedItem {
            item_id: "item-origin".into(),
            sealed: sealed_origin,
            raw_sealed: None,
            edit_sealed: None,
        },
        BundleSealedItem {
            item_id: "item-text".into(),
            sealed: sealed_text,
            raw_sealed: Some(sealed_raw),
            edit_sealed: None,
        },
        BundleSealedItem {
            item_id: "item-copy".into(),
            sealed: sealed_copy,
            raw_sealed: None,
            edit_sealed: None,
        },
    ];
    let bundle = DisclosureBundle::build(&manifest, sealed, |bytes| {
        signer
            .sign_detached(bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    })
    .unwrap();
    let bytes = bundle.to_bytes().unwrap();
    Fixture {
        secret,
        signer,
        signer_key,
        manifest,
        bundle,
        bytes,
    }
}

fn decrypt_item(f: &Fixture, item_id: &str) -> (Vec<u8>, Vec<u8>) {
    let sealed = f.bundle.sealed(item_id).unwrap();
    let inner = decrypt_inner(sealed, &f.secret).unwrap();
    let json = open(sealed, &f.secret).unwrap();
    (json, inner)
}

#[test]
fn every_opened_item_is_checked_against_the_signed_manifest() {
    let f = fixture();
    let checked = check_bundle(&f.bytes, &f.signer_key).unwrap();
    assert_eq!(checked.manifest, f.manifest);
    assert_eq!(checked.bundle_sha256, sha256_hex(&f.bytes));
    assert_eq!(checked.signer_fingerprint, f.signer.fingerprint());
    assert!(checked.signed_at.is_some());

    let mut items = Vec::new();
    for entry in &checked.manifest.items {
        let sealed = f.bundle.sealed(&entry.item_id).unwrap();
        let recipients = sealed_recipients(sealed).unwrap();
        assert_eq!(recipients.len(), 1, "{}", entry.item_id);
        assert!(recipients[0].is_post_quantum(), "{}", entry.item_id);

        let (json, inner) = decrypt_item(&f, &entry.item_id);
        let mut item = check_bundle_item(entry, &inner, &f.signer_key).unwrap();
        if let Some(raw_sealed) = f.bundle.raw_sealed(&entry.item_id) {
            let raw_inner = decrypt_inner(raw_sealed, &f.secret).unwrap();
            item.raw = Some(check_bundle_item_raw(entry, &raw_inner, &f.signer_key).unwrap());
        }
        assert_eq!(item.item_id, entry.item_id);
        assert_eq!(*item.json, json);
        assert_eq!(item.opened_sha256, sha256_hex(&json));
        let debug = format!("{item:?}");
        assert!(debug.contains("bytes redacted"), "{debug}");
        items.push(item);
    }

    let (_, copy_inner) = decrypt_item(&f, "item-copy");
    let (text_json, text_inner) = decrypt_item(&f, "item-text");
    let origin_entry = &checked.manifest.items[0];
    assert!(check_bundle_item(origin_entry, &copy_inner, &f.signer_key).is_err());
    assert!(check_bundle_item(origin_entry, &text_inner, &f.signer_key).is_err());
    let text_entry = &checked.manifest.items[1];
    assert!(matches!(
        check_bundle_item(text_entry, &unsigned_inner(&text_json), &f.signer_key),
        Err(SealError::Signature(_))
    ));

    // Stranger signer fails verification.
    let (stranger_signer, _) = common::signer();
    let keys = SealKeys::from_armored(&[&f.secret.public_armored], SystemTime::now()).unwrap();
    let text = SealedText::new(
        "item-text",
        OriginKind::Letter,
        origin_entry.target_id.clone(),
        at(),
        "the text of the named letter",
        None,
        None,
    )
    .unwrap();
    let stranger_sealed = keys.seal_text(&text, &stranger_signer).unwrap();
    let stranger_inner = decrypt_inner(&stranger_sealed, &f.secret).unwrap();
    assert!(matches!(
        check_bundle_item(text_entry, &stranger_inner, &f.signer_key),
        Err(SealError::Signature(_))
    ));

    type Change = Box<dyn Fn(&mut BundleItemEntry)>;
    let changes: Vec<(&str, Change)> = vec![
        (
            "recordId",
            Box::new(|e: &mut BundleItemEntry| e.record_id = "another-item".into()),
        ),
        (
            "targetId",
            Box::new(|e: &mut BundleItemEntry| e.target_id = "another-letter".into()),
        ),
        (
            "kind",
            Box::new(|e: &mut BundleItemEntry| e.target_type = OriginTargetType::Reply),
        ),
        (
            "sealedAt",
            Box::new(|e: &mut BundleItemEntry| e.bound_at = "2026-11-24T03:04:06Z".into()),
        ),
        (
            "contentSha256",
            Box::new(|e: &mut BundleItemEntry| e.content_sha256 = sha256_hex("another text")),
        ),
    ];
    for (name, change) in changes {
        let mut other = text_entry.clone();
        change(&mut other);
        match check_bundle_item(&other, &text_inner, &f.signer_key) {
            Err(SealError::Mismatch(message)) => {
                assert!(message.contains("item-text"), "{name}: {message}");
            }
            other => panic!("{name}: expected a mismatch, got {other:?}"),
        }
    }
    let mut wrong_reason = checked.manifest.items[2].clone();
    wrong_reason.reason = Some("AUTHOR_SUSPENDED".into());
    assert!(matches!(
        check_bundle_item(&wrong_reason, &copy_inner, &f.signer_key),
        Err(SealError::Mismatch(_))
    ));

    let documents = disclosure_documents(&checked, &items, "ko_KR", at());
    for needle in [
        "서울중앙지방법원",
        "2026-영장-204",
        "압수·수색영장",
        checked.bundle_sha256.as_str(),
        f.signer.fingerprint(),
        "2026-11-24 03:04:05 UTC",
        "2026-11-24 12:04:05 KST",
        "(3건)",
    ] {
        assert!(
            documents.provision.contains(needle),
            "{needle} is missing from provision:\n{}",
            documents.provision
        );
    }
    for (entry, item) in checked.manifest.items.iter().zip(&items) {
        assert!(documents.provision.contains(&entry.sealed_sha256));
        assert!(documents.provision.contains(&item.opened_sha256));
        assert!(documents.provision.contains(&entry.record_id));
    }
    let all = format!(
        "{}{}{}",
        documents.provision,
        documents.request.as_deref().unwrap(),
        documents.receipt.as_deref().unwrap()
    );
    for secret in [
        "the text of the named letter",
        "its processed text",
        "held reply",
        "held comment",
    ] {
        assert!(!all.contains(secret), "{secret} is in a document");
    }
    assert!(!all.contains("disclosureDoc."));
    assert!(!all.contains('{') && !all.contains('}'));
    let english = disclosure_documents(&checked, &items, "en_US", at());
    assert!(english.request.unwrap().contains("Article 18(5)"));
    assert!(english.provision.contains("Search and seizure warrant"));

    // A person's own records: one answer to them, and nothing that speaks of
    // an agency.
    let mut own = checked;
    own.manifest.ground = DisclosureGround::SubjectRequest;
    own.manifest.agency = hz_core::compliance::SUBJECT_REQUEST_AGENCY.into();
    for locale in ["ko_KR", "en_US", "zh_CN"] {
        let answer = disclosure_documents(&own, &items, locale, at());
        assert_eq!((answer.request, answer.receipt), (None, None));
        assert!(!answer.provision.contains("SELF"), "{}", answer.provision);
        assert!(!answer.provision.contains("disclosureDoc."));
        assert!(!answer.provision.contains('{'));
        assert!(answer.provision.contains("2026-영장-204"));
        assert!(answer.provision.contains(&items[0].opened_sha256));
    }
}

#[test]
fn a_changed_unsigned_or_foreign_bundle_is_refused() {
    let f = fixture();

    let mut edited = f.bundle.clone();
    edited.manifest = edited.manifest.replace("2026-영장-204", "2026-영장-999");
    let bytes = serde_json::to_vec(&edited).unwrap();
    assert!(matches!(
        check_bundle(&bytes, &f.signer_key),
        Err(SealError::Signature(_))
    ));

    let mut swapped = f.bundle.clone();
    swapped.items[0].sealed = swapped.items[2].sealed.clone();
    let bytes = serde_json::to_vec(&swapped).unwrap();
    assert!(matches!(
        check_bundle(&bytes, &f.signer_key),
        Err(SealError::Format(_))
    ));

    let mut unsigned_bundle = f.bundle.clone();
    unsigned_bundle.manifest_signature = None;
    let bytes = serde_json::to_vec(&unsigned_bundle).unwrap();
    match check_bundle(&bytes, &f.signer_key) {
        Err(SealError::Signature(message)) => assert!(message.contains("no signature")),
        other => panic!("expected a refusal, got {other:?}"),
    }

    let (_, stranger) = common::signer();
    let stranger_key = SignerKey::from_armored(&stranger.public_armored).unwrap();
    assert!(matches!(
        check_bundle(&f.bytes, &stranger_key),
        Err(SealError::Signature(_))
    ));

    assert!(matches!(
        check_bundle(b"{}", &f.signer_key),
        Err(SealError::Format(_))
    ));

    for bad in [
        "../escape",
        r"..\escape",
        "a/b",
        "C:x",
        "item.asc",
        "item id",
    ] {
        let mut manifest = f.manifest.clone();
        manifest.items[0].item_id = bad.to_owned();
        let mut sealed = vec![BundleSealedItem {
            item_id: bad.to_owned(),
            sealed: f.bundle.sealed("item-origin").unwrap().to_owned(),
            raw_sealed: None,
            edit_sealed: None,
        }];
        for id in ["item-text", "item-copy"] {
            sealed.push(BundleSealedItem {
                item_id: id.to_owned(),
                sealed: f.bundle.sealed(id).unwrap().to_owned(),
                raw_sealed: f.bundle.raw_sealed(id).map(str::to_owned),
                edit_sealed: f.bundle.edit_sealed(id).map(str::to_owned),
            });
        }
        let bundle = DisclosureBundle::build(&manifest, sealed, |bytes| {
            f.signer
                .sign_detached(bytes)
                .map(Some)
                .map_err(|e| e.to_string())
        })
        .unwrap();
        match check_bundle(&bundle.to_bytes().unwrap(), &f.signer_key) {
            Err(SealError::Format(message)) => {
                assert!(message.contains("plain id"), "{bad}: {message}")
            }
            other => panic!("{bad}: expected a refusal, got {other:?}"),
        }
    }
    check_bundle(&f.bytes, &f.signer_key).unwrap();
}

#[test]
fn a_detached_signature_covers_exactly_its_text() {
    let (signer, generated) = common::signer();
    let key = SignerKey::from_armored(&generated.public_armored).unwrap();
    let signature = signer.sign_detached(b"manifest text").unwrap();
    assert!(signature.starts_with("-----BEGIN 46HZ SERVER SIGNATURE V4-----"));
    assert!(
        key.verify_detached(b"manifest text", &signature)
            .unwrap()
            .is_some()
    );
    assert!(key.verify_detached(b"manifest texT", &signature).is_err());
    assert!(
        key.verify_detached(b"manifest text", "not a signature")
            .is_err()
    );
    let (_, other) = common::signer();
    let other_key = SignerKey::from_armored(&other.public_armored).unwrap();
    assert!(
        other_key
            .verify_detached(b"manifest text", &signature)
            .is_err()
    );
}

#[test]
fn item_files_are_named_by_position_and_id() {
    assert_eq!(sealed_file_name(3, "item-copy"), "003-item-copy.sealed.asc");
    assert_eq!(opened_file_name(3, "item-copy"), "003-item-copy.inner.json");
}
