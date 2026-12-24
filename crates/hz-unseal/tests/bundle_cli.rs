//! The bundle commands of `hz-unseal`: `bundle-info`, `open --bundle`, and
//! the OpenSSL 3.5+ emergency fallback pair `bundle-unpack` /
//! `check --bundle --opened`.

mod common;

use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, TimeZone, Utc};
use common::{
    CLASSICAL_SEALED, PASSPHRASE, arg, decrypt_inner, generate_cli, generate_key, json_of, line,
    stderr, stdout, unseal, unseal_with,
};
use hz_core::compliance::{
    BUNDLE_FORMAT, BundleItemEntry, BundleManifest, BundleSealedItem, DisclosureBundle, iso_secs,
};
use hz_core::crypto::sha256_hex;
use hz_core::{DisclosureGround, DisclosureItemKind, OriginTargetType};
use hz_seal::{
    CopyComment, CopyReply, OriginKind, SealKeys, SealedCopy, SealedOrigin, SealedRaw, SealedText,
    opened_file_name, raw_opened_file_name, raw_sealed_file_name, sealed_file_name,
    sealed_recipients,
};

fn at() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 24, 3, 4, 5).unwrap()
}

#[derive(Clone, Copy, PartialEq)]
enum To {
    Key,
    Other,
    Classical,
}

struct Fixture {
    signer_public: String,
    bytes: Vec<u8>,
}

fn fixture(public: &str, to: [To; 3], wrong_record: bool) -> Fixture {
    fixture_on(public, to, wrong_record, DisclosureGround::Warrant, None)
}

/// `edit`: the copy of the deleted letter carries the edited original inside,
/// sealed to that key.
fn fixture_on(
    public: &str,
    to: [To; 3],
    wrong_record: bool,
    ground: DisclosureGround,
    edit: Option<To>,
) -> Fixture {
    let keys = SealKeys::from_armored(&[public], SystemTime::now()).unwrap();
    let other_keys = SealKeys::load(
        &[common::fixture_path("second-good.asc")],
        SystemTime::now(),
    )
    .unwrap();
    let (signer, generated) = common::signer();
    let pick = |to: To, by_key: String, by_other: String| match to {
        To::Key => by_key,
        To::Other => by_other,
        To::Classical => CLASSICAL_SEALED.to_owned(),
    };

    let origin = SealedOrigin::sample(at());
    let sealed_origin = pick(
        to[0],
        keys.seal(&origin, &signer).unwrap(),
        other_keys.seal(&origin, &signer).unwrap(),
    );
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
    let sealed_text = pick(
        to[1],
        keys.seal_text(&text, &signer).unwrap(),
        other_keys.seal_text(&text, &signer).unwrap(),
    );
    let mut copy = SealedCopy::sample(at())
        .with_thread(
            vec![CopyReply::new("reply-held", "held reply", "held coached", at()).unwrap()],
            vec![CopyComment::new("comment-held", "passage", "held comment", at()).unwrap()],
        )
        .unwrap();
    copy.edit_sealed = edit.map(|edit| {
        let edited = SealedRaw::new(
            OriginKind::Letter,
            copy.binding.letter_id.clone(),
            at(),
            "the original as it was edited",
            None,
            None,
        )
        .unwrap();
        pick(
            edit,
            keys.seal_raw(&edited, &signer).unwrap(),
            other_keys.seal_raw(&edited, &signer).unwrap(),
        )
    });
    let sealed_copy = pick(
        to[2],
        keys.seal_copy(&copy, &signer).unwrap(),
        other_keys.seal_copy(&copy, &signer).unwrap(),
    );
    let raw = SealedRaw::new(
        OriginKind::Letter,
        origin.binding.target_id.clone(),
        at(),
        "unmasked original text of the named letter",
        None,
        None,
    )
    .unwrap();
    let sealed_raw = pick(
        to[1],
        keys.seal_raw(&raw, &signer).unwrap(),
        other_keys.seal_raw(&raw, &signer).unwrap(),
    );

    let items = vec![
        BundleItemEntry {
            item_id: "item-origin".into(),
            kind: DisclosureItemKind::Origin,
            target_type: OriginTargetType::Letter,
            target_id: origin.binding.target_id.clone(),
            record_id: if wrong_record {
                "someone-else".into()
            } else {
                origin.binding.record_id.clone()
            },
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
        ground,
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
        signer_public: generated.public_armored,
        bytes,
    }
}

fn place(dir: &Path, f: &Fixture, name: &str) {
    std::fs::write(dir.join(name), &f.bytes).unwrap();
    std::fs::write(dir.join("signer.asc"), &f.signer_public).unwrap();
}

#[test]
fn bundle_info_and_open_bundle_handle_all_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let key = generate_cli(dir.path(), "key", PASSPHRASE);
    let secret = arg(&key.join("secret.asc"));
    let public = std::fs::read_to_string(key.join("public.asc")).unwrap();
    let key_id = SealKeys::from_armored(&[&public], SystemTime::now())
        .unwrap()
        .recipients()
        .next()
        .unwrap()
        .encryption_fingerprint
        .clone();

    // 1. bundle-info classifies Key, Other, and Classical accurately.
    let f = fixture(&public, [To::Key, To::Other, To::Classical], false);
    place(dir.path(), &f, "mixed.json");
    let output = unseal(
        dir.path(),
        &[
            "bundle-info",
            "mixed.json",
            "--signer",
            "signer.asc",
            "--json",
        ],
    );
    assert!(output.status.success(), "{}", stdout(&output));
    let value = json_of(&output);
    let items = value["result"]["items"].as_array().unwrap();
    assert_eq!(items[0]["encryptedTo"][0]["keyId"], key_id.as_str());
    assert_eq!(items[0]["encryptedTo"][0]["algorithm"], "ML-KEM-1024");
    assert_eq!(items[0]["sealedClassical"], false);
    assert_ne!(items[1]["encryptedTo"][0]["keyId"], key_id.as_str());
    assert_eq!(items[2]["sealedClassical"], true);
    assert_eq!(items[2]["encryptedTo"][0]["algorithm"], "OpenPGP");

    // 2. open --bundle writes records and documents only when all match.
    let open_bundle = |bundle: &str, out: &str, input: &[u8], stdin_flag: bool| {
        let mut args = vec![
            "open",
            "--bundle",
            bundle,
            "--signer",
            "signer.asc",
            "--secret",
            secret.as_str(),
            "--out",
            out,
            "--lang",
            "en_US",
            "--json",
        ];
        if stdin_flag {
            args.push("--passphrase-stdin");
        }
        unseal_with(dir.path(), &args, input)
    };

    let f_good = fixture(&public, [To::Key; 3], false);
    place(dir.path(), &f_good, "good.json");
    let output = open_bundle("good.json", "documents", &line(PASSPHRASE), true);
    assert!(output.status.success(), "{}", stdout(&output));
    let text = stdout(&output);
    let value = json_of(&output);
    assert_eq!(value["command"], "open-bundle");
    assert!(
        value["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["status"] == "MATCH")
    );
    for sealed in [
        "192.0.2.46",
        "sample device",
        "the text of the named letter",
        "unmasked original text of the named letter",
    ] {
        assert!(!text.contains(sealed), "{sealed} leaked");
    }
    assert_eq!(
        SealedOrigin::from_json(
            &std::fs::read(dir.path().join("documents/001-item-origin.opened.json")).unwrap()
        )
        .unwrap(),
        SealedOrigin::sample(at())
    );
    let opened_raw = SealedRaw::from_json(
        &std::fs::read(dir.path().join("documents/002-item-text.raw.opened.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        opened_raw.text,
        "unmasked original text of the named letter"
    );
    assert_eq!(
        json_of(&open_bundle("good.json", "documents", b"", false))["error"]["code"],
        "EXISTS"
    );

    // A person's own records: one answer to them, and no paper for an agency.
    // The copy in the fixture holds a reply and a comment of other people.
    let f_own = fixture_on(
        &public,
        [To::Key; 3],
        false,
        DisclosureGround::SubjectRequest,
        Some(To::Key),
    );
    place(dir.path(), &f_own, "own.json");
    let output = open_bundle("own.json", "answer", &line(PASSPHRASE), true);
    assert!(output.status.success(), "{}", stdout(&output));
    let value = json_of(&output);
    let files = &value["result"]["files"];
    assert_eq!(files["provision"], "answer.txt");
    assert!(files["request"].is_null() && files["receipt"].is_null());
    let items = value["result"]["items"].as_array().unwrap();
    assert_eq!(items[2]["othersWriting"], true);
    assert!(items[0].get("othersWriting").is_none());
    let answer = std::fs::read_to_string(dir.path().join("answer/answer.txt")).unwrap();
    assert!(!answer.contains("the text of the named letter"));
    // What they wrote is in neither the file nor the hash the answer states.
    let record = items[2]["itemId"].as_str().unwrap();
    let copy = std::fs::read(dir.path().join(format!("answer/003-{record}.opened.json"))).unwrap();
    let left = String::from_utf8(copy.clone()).unwrap();
    for others in ["replies", "comments", "held reply", "held comment"] {
        assert!(!left.contains(others), "{others}");
    }
    assert!(SealedCopy::from_json(&copy).unwrap().replies.is_empty());
    let hash = sha256_hex(&copy);
    assert!(answer.contains(&hash));
    assert!(!answer.contains(items[2]["openedSha256"].as_str().unwrap()));
    for absent in ["provision.txt", "request-art18-5.txt", "receipt.txt"] {
        assert!(!dir.path().join("answer").join(absent).exists(), "{absent}");
    }
    // The edited original has a seal of its own inside the copy: opened too.
    let edited = std::fs::read(
        dir.path()
            .join(format!("answer/003-{record}.edit.opened.json")),
    )
    .unwrap();
    assert_eq!(
        SealedRaw::from_json(&edited).unwrap().text,
        "the original as it was edited"
    );
    assert!(answer.contains(&sha256_hex(&edited)));
    assert_eq!(value["warnings"], serde_json::json!([]));

    // Sealed to an earlier key it stays closed, and the report says so; the
    // rest is not held back.
    let f_older = fixture_on(
        &public,
        [To::Key; 3],
        false,
        DisclosureGround::Warrant,
        Some(To::Other),
    );
    place(dir.path(), &f_older, "older.json");
    let output = open_bundle("older.json", "older", &line(PASSPHRASE), true);
    assert!(output.status.success(), "{}", stdout(&output));
    let value = json_of(&output);
    let warning = value["warnings"][0].as_str().unwrap();
    assert!(warning.starts_with("item 3: ") && warning.contains("editSealed"));

    // A ground this build does not know (a newer server's): refused as a
    // whole, before the passphrase, and nothing is written.
    let unknown = String::from_utf8(f_good.bytes.clone())
        .unwrap()
        .replace("WARRANT", "NEWER_GROUND");
    std::fs::write(dir.path().join("newer.json"), unknown).unwrap();
    let output = open_bundle("newer.json", "newer", &line(PASSPHRASE), true);
    assert_eq!(output.status.code(), Some(1));
    assert!(!dir.path().join("newer").exists());

    // Failure modes: MISMATCH, NOT_RECIPIENT, SEALED_CLASSICAL write nothing.
    for (name, to, wrong_record, failing, code) in [
        ("mismatch.json", [To::Key; 3], true, 0, "MISMATCH"),
        (
            "other.json",
            [To::Key, To::Key, To::Other],
            false,
            2,
            "NOT_RECIPIENT",
        ),
        (
            "classical.json",
            [To::Key, To::Classical, To::Key],
            false,
            1,
            "SEALED_CLASSICAL",
        ),
    ] {
        let f = fixture(&public, to, wrong_record);
        place(dir.path(), &f, name);
        let out = format!("out-{name}");
        let output = open_bundle(name, &out, &line(PASSPHRASE), true);
        assert_eq!(output.status.code(), Some(1), "{name}");
        let value = json_of(&output);
        assert_eq!(value["error"]["code"], code, "{name}: {value}");
        assert_eq!(value["result"]["items"][failing]["code"], code);
        assert!(!dir.path().join(&out).exists());
    }
}

#[test]
fn the_openssl_fallback_bundle_unpack_and_check_round_trip() {
    let secret = generate_key("46Hz representative (test)");
    let f = fixture(&secret.public_armored, [To::Key; 3], false);
    for item in DisclosureBundle::from_bytes(&f.bytes).unwrap().items {
        assert!(
            sealed_recipients(&item.sealed)
                .unwrap()
                .iter()
                .all(|r| r.is_post_quantum())
        );
    }
    let dir = tempfile::tempdir().unwrap();
    place(dir.path(), &f, "bundle.json");

    let output = unseal(
        dir.path(),
        &[
            "bundle-unpack",
            "bundle.json",
            "--signer",
            "signer.asc",
            "--out",
            "sealed",
            "--json",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let unpacked = json_of(&output);
    assert_eq!(unpacked["command"], "bundle-unpack");
    let items = unpacked["result"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[2]["sealedFile"], "003-item-copy.sealed.asc");
    assert_eq!(items[2]["openedFile"], "003-item-copy.inner.json");
    assert!(dir.path().join("sealed/seal-signer.spki.pem").is_file());
    assert!(
        dir.path()
            .join("sealed/001-item-origin.r0.kem.ct.bin")
            .is_file()
    );
    assert!(
        dir.path()
            .join("sealed/001-item-origin.meta.json")
            .is_file()
    );

    // Text mode mentions OpenSSL 3.5+ pkeyutl -decap and secret-openssl.pem.
    let dir_text = tempfile::tempdir().unwrap();
    place(dir_text.path(), &f, "bundle.json");
    let output = unseal(
        dir_text.path(),
        &[
            "bundle-unpack",
            "bundle.json",
            "--signer",
            "signer.asc",
            "--out",
            "sealed",
        ],
    );
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(
        text.contains("openssl pkeyutl -decap -inkey secret-openssl.pem"),
        "{text}"
    );

    // Decrypt each item (and attached 46hz-raw-v1) to NNN-<id>.inner.json and verify with check --bundle --opened.
    let opened = dir.path().join("sealed");
    for (position, item_id) in [(1, "item-origin"), (2, "item-text"), (3, "item-copy")] {
        let sealed =
            std::fs::read_to_string(opened.join(sealed_file_name(position, item_id))).unwrap();
        let inner = decrypt_inner(&sealed, &secret).unwrap();
        std::fs::write(opened.join(opened_file_name(position, item_id)), inner).unwrap();
    }
    let raw_sealed =
        std::fs::read_to_string(opened.join(raw_sealed_file_name(2, "item-text"))).unwrap();
    let raw_inner = decrypt_inner(&raw_sealed, &secret).unwrap();
    std::fs::write(opened.join(raw_opened_file_name(2, "item-text")), raw_inner).unwrap();

    let output = unseal(
        dir.path(),
        &[
            "check",
            "--bundle",
            "bundle.json",
            "--signer",
            "signer.asc",
            "--opened",
            "sealed",
            "--out",
            "documents",
            "--lang",
            "en_US",
            "--json",
        ],
    );
    assert!(output.status.success(), "{}", stdout(&output));
    let checked = json_of(&output);
    assert_eq!(checked["ok"], true);
    assert!(
        checked["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["status"] == "MATCH")
    );
    assert!(
        dir.path()
            .join("documents/001-item-origin.opened.json")
            .is_file()
    );
    assert!(
        dir.path()
            .join("documents/002-item-text.raw.opened.json")
            .is_file()
    );
    assert!(dir.path().join("documents/provision.txt").is_file());
}
