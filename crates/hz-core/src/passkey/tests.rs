//! The passkey verifier against vectors built elsewhere (.NET's ECDSA and
//! RSA with hand-assembled CBOR, RFC 8032), against the software
//! authenticator, and against every way a ceremony can be tampered with.

use super::testing::*;
use super::*;

const RP: &str = "example.org";
const ORIGIN: &str = "https://example.org";
const HANDLE: &[u8] = b"0123456789abcdef0123456789abcdef";

fn rp() -> RelyingParty {
    RelyingParty::from_env(Some(RP), Some(ORIGIN), true).unwrap()
}

fn h(text: &str) -> Vec<u8> {
    hex::decode(text).unwrap()
}

// ─────────────── vectors made with .NET (System.Security.Cryptography) ───────────────
// rp id `example.org`, origin `https://example.org`, challenge
// SHA-256("46hz passkey vector challenge"); registration flags UP|UV|AT,
// counter 0, zero AAGUID, attestation `none`; assertion flags UP|UV. The
// generator signed `authenticatorData || SHA-256(clientDataJSON)` with its
// own ECDSA (DER) and RSA PKCS#1 v1.5 and threw the private keys away.

const CHALLENGE: &str = "1234dd66a0680f48ce6fd8d02b015a90a3dd2a97b254c8674aab7153a0fe7354";
const CDJ_CREATE: &str = "7b2274797065223a22776562617574686e2e637265617465222c226368616c6c656e6765223a22456a54645a71426f44306a4f62396a514b7746616b4b50644b706579564d686e537174785536442d633151222c226f726967696e223a2268747470733a2f2f6578616d706c652e6f7267222c2263726f73734f726967696e223a66616c73657d";
const CDJ_GET: &str = "7b2274797065223a22776562617574686e2e676574222c226368616c6c656e6765223a22456a54645a71426f44306a4f62396a514b7746616b4b50644b706579564d686e537174785536442d633151222c226f726967696e223a2268747470733a2f2f6578616d706c652e6f7267222c2263726f73734f726967696e223a66616c73657d";

struct Vector {
    alg: i64,
    sign_count: u32,
    credential_id: &'static str,
    cose: &'static str,
    attestation_object: &'static str,
    auth_data: &'static str,
    signature: &'static str,
}

const ES256: Vector = Vector {
    alg: COSE_ALG_ES256,
    sign_count: 1,
    credential_id: "d10ba9b9e590d2e3dc0b63216f779bbc",
    cose: "a501020326200121582079bcbba410bfee236630fced6978a62dd324bba1ae035d04d96fcc0804d00250225820e82ed3a7724c2d3fda0fdcae4c393fc9bdc9a72ccb313c340156df4cb161dc62",
    attestation_object: "a363666d74646e6f6e656761747453746d74a06861757468446174615894bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b54500000000000000000000000000000000000000000010d10ba9b9e590d2e3dc0b63216f779bbca501020326200121582079bcbba410bfee236630fced6978a62dd324bba1ae035d04d96fcc0804d00250225820e82ed3a7724c2d3fda0fdcae4c393fc9bdc9a72ccb313c340156df4cb161dc62",
    auth_data: "bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b50500000001",
    signature: "304402206801e14e2a542f7e66b67984486d778233ce754ac451e2da9f773e80f2aa3a4b02204b78bba6e52d9a2968e284a194bca4abd0d01ca0c4fe66a0c4d8c2bd0db2009b",
};

const RS256: Vector = Vector {
    alg: COSE_ALG_RS256,
    sign_count: 5,
    credential_id: "5e5eaaf18693aae7df111ae8ca9b08878ea21bbff446adbdf13c6d51c408f43b",
    cose: "a401030339010020590100c6f85cf3574764c98a2d88c568903cc0d3d0751779b368600a6dbf14c33ace46090108e08b09dfd04aece8b1d64914224ab87b3e80e271cbb8201f9886d6ffa87f7daf88bf92b39c323c510cd4581453b84c88d8d2f08604dfd5169c92864ac25bb16b7c40c8e7276de9aa6ac5137a1f3eb77b14c0f6320abc28fc79096dadb7e0d00c31851381c56b09501bb740d34e92f16c5179aa00332f1c17afe621291b2961c6ea4ae12f5ef5610e55f7f168bac5c7b686691752ed4ab1af1c9afb82349767bf65e191737995ab9bc5f11531586eb33a16459314a3bd2e7cdd9354b7a0b9df4fa30613ed8cb215898af6f4644dd4734df5261fc7af7a6185cfbfb071752143010001",
    attestation_object: "a363666d74646e6f6e656761747453746d74a0686175746844617461590167bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b545000000000000000000000000000000000000000000205e5eaaf18693aae7df111ae8ca9b08878ea21bbff446adbdf13c6d51c408f43ba401030339010020590100c6f85cf3574764c98a2d88c568903cc0d3d0751779b368600a6dbf14c33ace46090108e08b09dfd04aece8b1d64914224ab87b3e80e271cbb8201f9886d6ffa87f7daf88bf92b39c323c510cd4581453b84c88d8d2f08604dfd5169c92864ac25bb16b7c40c8e7276de9aa6ac5137a1f3eb77b14c0f6320abc28fc79096dadb7e0d00c31851381c56b09501bb740d34e92f16c5179aa00332f1c17afe621291b2961c6ea4ae12f5ef5610e55f7f168bac5c7b686691752ed4ab1af1c9afb82349767bf65e191737995ab9bc5f11531586eb33a16459314a3bd2e7cdd9354b7a0b9df4fa30613ed8cb215898af6f4644dd4734df5261fc7af7a6185cfbfb071752143010001",
    auth_data: "bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b50500000005",
    signature: "a9dd207e85d304000822c3d9c946c90950d0fce3c8aa82d3dd48377b13f1c81149bcc72c951d6e454d4eddb100f730ee5652e107ba485861a349f639ff7bfbcc6efe4f39b96810efbb9f3c69db9fd568a711957f67777c474043ac144ebdd1773a6313111494ecdca29aec1ee1a5326d7d4ccc6933052910596260b04ee49be1ecbd6b9845f9d5e9f5f8a2f9325ebadbb8427e547c0c9a68d3fcf0f8176ff38325896e42f539030c5006ac37c4bf1a1bcfb32936bdb316679b38fb2529bc757c95493109c385b520dff54da0124f974aee172ec7293cdf3a7f207ccb9ed8c4858df06f3cca48d970e63e68ae6c2ef197dea16809e089e4d370bbc380846e0bd0",
};

fn check_vector(v: &Vector) {
    let challenge = h(CHALLENGE);
    let credential_id = h(v.credential_id);
    let attestation_object = h(v.attestation_object);
    let client_data = h(CDJ_CREATE);
    let registration = verify_registration(
        &rp(),
        &challenge,
        &RegistrationResponse {
            raw_id: &credential_id,
            client_data_json: &client_data,
            attestation_object: &attestation_object,
        },
    )
    .unwrap();
    assert_eq!(
        registration,
        VerifiedRegistration {
            credential_id: credential_id.clone(),
            public_key_cose: h(v.cose),
            alg: v.alg,
            sign_count: 0,
            backup_eligible: false,
            backup_state: false,
        }
    );
    assert_eq!(cose_key_algorithm(&registration.public_key_cose), Ok(v.alg));

    let auth_data = h(v.auth_data);
    let signature = h(v.signature);
    let get = h(CDJ_GET);
    let stored = StoredCredential {
        credential_id: &credential_id,
        public_key_cose: &registration.public_key_cose,
        alg: v.alg,
        sign_count: 0,
        backup_eligible: false,
        user_handle: HANDLE,
    };
    let response = AssertionResponse {
        raw_id: &credential_id,
        client_data_json: &get,
        authenticator_data: &auth_data,
        signature: &signature,
        user_handle: Some(HANDLE),
    };
    assert_eq!(
        verify_assertion(&rp(), &challenge, &stored, &response, true),
        Ok(VerifiedAssertion {
            sign_count: v.sign_count,
            backup_state: false,
        })
    );
    // One flipped bit anywhere in the signature, or in what it covers.
    for i in [0, signature.len() / 2, signature.len() - 1] {
        let mut bad = signature.clone();
        bad[i] ^= 0x01;
        assert!(
            verify_assertion(
                &rp(),
                &challenge,
                &stored,
                &AssertionResponse {
                    signature: &bad,
                    ..response
                },
                true,
            )
            .is_err(),
            "signature byte {i}"
        );
    }
    let mut later = auth_data.clone();
    later[36] = later[36].wrapping_add(1);
    assert_eq!(
        verify_assertion(
            &rp(),
            &challenge,
            &stored,
            &AssertionResponse {
                authenticator_data: &later,
                ..response
            },
            true,
        ),
        Err(PasskeyError::Signature),
        "the counter is signed"
    );
    // The counter rule against the vector's counter.
    let equal = StoredCredential {
        sign_count: v.sign_count,
        ..stored
    };
    assert_eq!(
        verify_assertion(&rp(), &challenge, &equal, &response, true),
        Err(PasskeyError::Counter)
    );
    let ahead = StoredCredential {
        sign_count: v.sign_count + 1,
        ..stored
    };
    assert_eq!(
        verify_assertion(&rp(), &challenge, &ahead, &response, true),
        Err(PasskeyError::Counter)
    );
    // Another relying party never accepts it.
    let other =
        RelyingParty::from_env(Some("example.com"), Some("https://example.com"), true).unwrap();
    assert!(verify_assertion(&other, &challenge, &stored, &response, true).is_err());
}

#[test]
fn dotnet_es256_vector_registers_and_signs_in() {
    check_vector(&ES256);
}

#[test]
fn dotnet_rs256_vector_registers_and_signs_in() {
    check_vector(&RS256);
}

/// RFC 8032 section 7.1, TEST 1 (the empty message).
#[test]
fn rfc_8032_ed25519_vector_verifies() {
    let mut public = [0u8; 32];
    public.copy_from_slice(&h(
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
    ));
    let signature = h(
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    );
    let key = PublicKey::Ed25519(public);
    assert_eq!(verify_signature(&key, b"", &signature), Ok(()));
    assert_eq!(
        verify_signature(&key, b"x", &signature),
        Err(PasskeyError::Signature)
    );
    // The same key through its COSE form.
    let (parsed, alg) = parse_cose_key(&cose_ed25519(&public)).unwrap();
    assert_eq!((parsed, alg), (key, COSE_ALG_EDDSA));
}

// ─────────────── the software authenticator ───────────────

fn registered(auth: &mut SoftAuthenticator) -> VerifiedRegistration {
    let challenge = [7u8; 32];
    let registration = auth.register(&challenge, ORIGIN, HANDLE);
    verify_registration(&rp(), &challenge, &registration.response()).unwrap()
}

fn stored_from(registration: &VerifiedRegistration, sign_count: u32) -> StoredCredential<'_> {
    StoredCredential {
        credential_id: &registration.credential_id,
        public_key_cose: &registration.public_key_cose,
        alg: registration.alg,
        sign_count,
        backup_eligible: registration.backup_eligible,
        user_handle: HANDLE,
    }
}

#[test]
fn software_passkeys_register_and_sign_in() {
    for (mut auth, synced) in [
        (SoftAuthenticator::es256(RP), false),
        (SoftAuthenticator::ed25519(RP), false),
        (SoftAuthenticator::es256(RP).synced(), true),
        (SoftAuthenticator::ed25519(RP).synced(), true),
    ] {
        let registration = registered(&mut auth);
        assert_eq!(registration.credential_id, auth.credential_id());
        assert_eq!(registration.public_key_cose, auth.public_key_cose());
        assert_eq!(registration.alg, auth.alg());
        assert_eq!(registration.sign_count, 0);
        assert_eq!(
            (registration.backup_eligible, registration.backup_state),
            (synced, synced)
        );
        let mut count = registration.sign_count;
        for round in 0..3u8 {
            let challenge = [round; 32];
            let assertion = auth.assert(&challenge, ORIGIN);
            let verified = verify_assertion(
                &rp(),
                &challenge,
                &stored_from(&registration, count),
                &assertion.response(),
                true,
            )
            .unwrap();
            assert_eq!(verified.backup_state, synced);
            if synced {
                assert_eq!(verified.sign_count, 0, "a synced passkey never counts");
            } else {
                assert_eq!(verified.sign_count, count + 1);
            }
            count = next_sign_count(count, verified.sign_count);
        }
        // The JSON a browser posts carries the same bytes.
        let challenge = [9u8; 32];
        let json = auth.assert(&challenge, ORIGIN).to_json();
        assert_eq!(json["type"], "public-key");
        assert_eq!(
            from_base64url(json["rawId"].as_str().unwrap()).unwrap(),
            auth.credential_id()
        );
        assert_eq!(
            from_base64url(json["response"]["userHandle"].as_str().unwrap()).unwrap(),
            HANDLE
        );
        let challenge_back = client_data_challenge(
            &from_base64url(json["response"]["clientDataJSON"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(challenge_back, challenge);
        let registration_json = auth.register(&challenge, ORIGIN, HANDLE).to_json();
        assert!(registration_json["response"]["attestationObject"].is_string());
    }
}

#[test]
fn the_development_relying_party_takes_any_localhost_port() {
    let dev = RelyingParty::development();
    let mut auth = SoftAuthenticator::es256(DEVELOPMENT_RP_ID);
    let challenge = [1u8; 32];
    let registration = auth.register(&challenge, "http://localhost:3000", HANDLE);
    let verified = verify_registration(&dev, &challenge, &registration.response()).unwrap();
    let assertion = auth.assert(&challenge, "http://localhost:46046");
    assert!(
        verify_assertion(
            &dev,
            &challenge,
            &stored_from(&verified, 0),
            &assertion.response(),
            true,
        )
        .is_ok()
    );
    let assertion = auth.assert(&challenge, "http://127.0.0.1:3000");
    assert_eq!(
        verify_assertion(
            &dev,
            &challenge,
            &stored_from(&verified, 0),
            &assertion.response(),
            true,
        ),
        Err(PasskeyError::Origin)
    );
}

// ─────────────── tampering ───────────────

#[test]
fn registrations_with_wrong_client_data_are_refused() {
    let mut auth = SoftAuthenticator::es256(RP);
    let challenge = [3u8; 32];
    let good = auth.register(&challenge, ORIGIN, HANDLE);
    let with_client_data = |client_data_json: Vec<u8>| {
        let registration = Registration {
            client_data_json,
            ..good.clone()
        };
        verify_registration(&rp(), &challenge, &registration.response())
    };
    assert!(with_client_data(good.client_data_json.clone()).is_ok());
    for (client_data, error) in [
        (
            client_data_json(CEREMONY_GET, &challenge, ORIGIN),
            PasskeyError::CeremonyType,
        ),
        (
            client_data_json(CEREMONY_CREATE, &[4u8; 32], ORIGIN),
            PasskeyError::Challenge,
        ),
        (
            client_data_json(CEREMONY_CREATE, &challenge[..31], ORIGIN),
            PasskeyError::Challenge,
        ),
        (
            client_data_json(CEREMONY_CREATE, &challenge, "https://evil.example"),
            PasskeyError::Origin,
        ),
        (
            client_data_json(CEREMONY_CREATE, &challenge, "https://example.org:8443"),
            PasskeyError::Origin,
        ),
        (
            client_data_json(CEREMONY_CREATE, &challenge, "http://example.org"),
            PasskeyError::Origin,
        ),
        (
            client_data_json(CEREMONY_CREATE, &challenge, "https://example.org/"),
            PasskeyError::Origin,
        ),
        (
            format!(
                r#"{{"type":"webauthn.create","challenge":"{}","origin":"{ORIGIN}","crossOrigin":true}}"#,
                base64url(&challenge)
            )
            .into_bytes(),
            PasskeyError::CrossOrigin,
        ),
        (
            format!(
                r#"{{"type":"webauthn.create","challenge":"{}","origin":"{ORIGIN}","crossOrigin":false,"topOrigin":"https://parent.example"}}"#,
                base64url(&challenge)
            )
            .into_bytes(),
            PasskeyError::CrossOrigin,
        ),
        (
            format!(
                r#"{{"type":"webauthn.create","challenge":"{}=","origin":"{ORIGIN}"}}"#,
                base64url(&challenge)
            )
            .into_bytes(),
            PasskeyError::Challenge,
        ),
        (
            format!(
                r#"{{"type":"webauthn.create","type":"webauthn.create","challenge":"{}","origin":"{ORIGIN}"}}"#,
                base64url(&challenge)
            )
            .into_bytes(),
            PasskeyError::ClientData,
        ),
        (
            format!(r#"{{"type":"webauthn.create","origin":"{ORIGIN}"}}"#).into_bytes(),
            PasskeyError::ClientData,
        ),
        (b"not json".to_vec(), PasskeyError::ClientData),
        (Vec::new(), PasskeyError::ClientData),
    ] {
        assert_eq!(
            with_client_data(client_data.clone()),
            Err(error),
            "{}",
            String::from_utf8_lossy(&client_data)
        );
    }
    // Fields a browser adds are ignored; no expected challenge matches nothing.
    let extra = format!(
        r#"{{"type":"webauthn.create","challenge":"{}","origin":"{ORIGIN}","crossOrigin":false,"other_keys_can_be_added_here":"do not compare clientDataJSON against a template"}}"#,
        base64url(&challenge)
    );
    assert!(with_client_data(extra.into_bytes()).is_ok());
    assert_eq!(
        verify_registration(&rp(), &[], &good.response()),
        Err(PasskeyError::Challenge)
    );
}

#[test]
fn registrations_with_wrong_authenticator_data_are_refused() {
    let challenge = [5u8; 32];
    let register = |auth: &mut SoftAuthenticator| {
        let registration = auth.register(&challenge, ORIGIN, HANDLE);
        verify_registration(&rp(), &challenge, &registration.response())
    };
    let mut no_uv = SoftAuthenticator::es256(RP);
    no_uv.user_verified = false;
    assert_eq!(register(&mut no_uv), Err(PasskeyError::UserVerification));
    let mut no_up = SoftAuthenticator::es256(RP);
    no_up.user_present = false;
    assert_eq!(register(&mut no_up), Err(PasskeyError::UserPresence));
    let mut odd_backup = SoftAuthenticator::es256(RP);
    odd_backup.backup_state = true;
    assert_eq!(register(&mut odd_backup), Err(PasskeyError::BackupFlags));
    assert_eq!(
        register(&mut SoftAuthenticator::es256("example.com")),
        Err(PasskeyError::RpIdHash)
    );
    // `rawId` must be the credential the authenticator data names.
    let mut auth = SoftAuthenticator::es256(RP);
    let good = auth.register(&challenge, ORIGIN, HANDLE);
    let other_id = Registration {
        raw_id: vec![1, 2, 3],
        ..good.clone()
    };
    assert_eq!(
        verify_registration(&rp(), &challenge, &other_id.response()),
        Err(PasskeyError::CredentialId)
    );

    let with_auth_data = |auth_data: Vec<u8>| {
        let registration = Registration {
            attestation_object: attestation_object_none(&auth_data),
            ..good.clone()
        };
        verify_registration(&rp(), &challenge, &registration.response())
    };
    let data = auth.authenticator_data(true);
    assert!(with_auth_data(data.clone()).is_ok());
    // No attested credential at all.
    assert_eq!(
        with_auth_data(auth.authenticator_data(false)),
        Err(PasskeyError::NoCredential)
    );
    // Trailing bytes, a cut COSE key, an id longer than what follows.
    let mut trailing = data.clone();
    trailing.push(0);
    assert_eq!(
        with_auth_data(trailing),
        Err(PasskeyError::AuthenticatorData)
    );
    assert_eq!(
        with_auth_data(data[..data.len() - 1].to_vec()),
        Err(PasskeyError::PublicKey)
    );
    let id_at = 37 + 16;
    for (len, error) in [
        (0u16, PasskeyError::CredentialId),
        (1024, PasskeyError::CredentialId),
        (u16::MAX, PasskeyError::CredentialId),
        (1000, PasskeyError::AuthenticatorData),
    ] {
        let mut bad = data.clone();
        bad[id_at..id_at + 2].copy_from_slice(&len.to_be_bytes());
        assert_eq!(with_auth_data(bad), Err(error), "id length {len}");
    }
    assert_eq!(
        with_auth_data(data[..36].to_vec()),
        Err(PasskeyError::AuthenticatorData)
    );
    assert_eq!(
        with_auth_data(data[..37 + 10].to_vec()),
        Err(PasskeyError::AuthenticatorData)
    );
    // Extensions after the key: a map is read past, anything else refused.
    let mut with_extensions = data.clone();
    with_extensions[32] |= 0x80;
    let mut map = with_extensions.clone();
    map.extend_from_slice(&h("a16b6372656450726f7465637402"));
    assert!(with_auth_data(map).is_ok());
    assert_eq!(
        with_auth_data(with_extensions.clone()),
        Err(PasskeyError::AuthenticatorData)
    );
    let mut not_a_map = with_extensions;
    not_a_map.push(0x01);
    assert_eq!(
        with_auth_data(not_a_map),
        Err(PasskeyError::AuthenticatorData)
    );
}

#[test]
fn malformed_attestation_objects_are_refused() {
    let challenge = [6u8; 32];
    let mut auth = SoftAuthenticator::es256(RP);
    let good = auth.register(&challenge, ORIGIN, HANDLE);
    let auth_data = auth.authenticator_data(true);
    let with_object = |object: Vec<u8>| {
        let registration = Registration {
            attestation_object: object,
            ..good.clone()
        };
        verify_registration(&rp(), &challenge, &registration.response())
    };
    let text = |s: &str| Value::Text(s.into());
    let object = |entries: Vec<(Value, Value)>| cbor::encode(&Value::Map(entries));
    let fmt = |name: &str| (text("fmt"), text(name));
    let statement = |entries: Vec<(Value, Value)>| (text("attStmt"), Value::Map(entries));
    let data = (text("authData"), Value::Bytes(auth_data.clone()));
    // Another format's statement is never evaluated (attestation `none`).
    assert!(
        with_object(object(vec![
            fmt("packed"),
            statement(vec![(text("alg"), Value::Integer(-7))]),
            data.clone(),
        ]))
        .is_ok()
    );
    for bad in [
        object(vec![
            fmt("none"),
            statement(vec![(text("sig"), Value::Bytes(vec![1]))]),
            data.clone(),
        ]),
        object(vec![statement(vec![]), data.clone()]),
        object(vec![fmt("none"), data.clone()]),
        object(vec![fmt("none"), statement(vec![])]),
        object(vec![
            (text("fmt"), Value::Integer(1)),
            statement(vec![]),
            data.clone(),
        ]),
        object(vec![
            fmt("none"),
            statement(vec![]),
            (text("authData"), text("not bytes")),
        ]),
        cbor::encode(&Value::Array(vec![])),
        vec![0xa3],
        b"not cbor".to_vec(),
        Vec::new(),
    ] {
        assert_eq!(
            with_object(bad.clone()),
            Err(PasskeyError::AttestationObject),
            "{}",
            hex::encode(&bad)
        );
    }
    let mut trailing = good.attestation_object.clone();
    trailing.push(0);
    assert_eq!(with_object(trailing), Err(PasskeyError::AttestationObject));
}

#[test]
fn assertions_with_wrong_client_data_are_refused() {
    let mut auth = SoftAuthenticator::es256(RP);
    let registration = registered(&mut auth);
    let stored = stored_from(&registration, 0);
    let challenge = [8u8; 32];
    let data = auth.authenticator_data(false);
    let check = |client_data: Vec<u8>| {
        let assertion = auth.signed_assertion(client_data, data.clone());
        verify_assertion(&rp(), &challenge, &stored, &assertion.response(), true)
    };
    assert!(check(client_data_json(CEREMONY_GET, &challenge, ORIGIN)).is_ok());
    for (client_data, error) in [
        (
            client_data_json(CEREMONY_CREATE, &challenge, ORIGIN),
            PasskeyError::CeremonyType,
        ),
        (
            client_data_json(CEREMONY_GET, &[9u8; 32], ORIGIN),
            PasskeyError::Challenge,
        ),
        (
            client_data_json(CEREMONY_GET, &challenge, "https://login.example.org"),
            PasskeyError::Origin,
        ),
        (
            format!(
                r#"{{"type":"webauthn.get","challenge":"{}","origin":"{ORIGIN}","crossOrigin":true}}"#,
                base64url(&challenge)
            )
            .into_bytes(),
            PasskeyError::CrossOrigin,
        ),
        (
            format!(
                r#"{{"type":"webauthn.get","challenge":"{}","origin":"{ORIGIN}","topOrigin":"https://parent.example"}}"#,
                base64url(&challenge)
            )
            .into_bytes(),
            PasskeyError::CrossOrigin,
        ),
        (b"{}".to_vec(), PasskeyError::ClientData),
    ] {
        assert_eq!(check(client_data), Err(error));
    }
}

#[test]
fn assertions_with_wrong_authenticator_data_are_refused() {
    let challenge = [10u8; 32];
    let mut auth = SoftAuthenticator::es256(RP);
    let registration = registered(&mut auth);
    let stored = stored_from(&registration, 0);
    let client_data = client_data_json(CEREMONY_GET, &challenge, ORIGIN);
    let check = |auth: &SoftAuthenticator, data: Vec<u8>| {
        let assertion = auth.signed_assertion(client_data.clone(), data);
        verify_assertion(&rp(), &challenge, &stored, &assertion.response(), true)
    };
    assert!(check(&auth, auth.authenticator_data(false)).is_ok());
    let flagged = |flags: u8| {
        let mut data = auth.authenticator_data(false);
        data[32] = flags;
        data
    };
    assert_eq!(check(&auth, flagged(0x04)), Err(PasskeyError::UserPresence));
    assert_eq!(
        check(&auth, flagged(0x01)),
        Err(PasskeyError::UserVerification)
    );
    assert_eq!(check(&auth, flagged(0x15)), Err(PasskeyError::BackupFlags));
    // The eligibility a passkey registered with never changes.
    assert_eq!(check(&auth, flagged(0x0d)), Err(PasskeyError::BackupFlags));
    // Attested credential data has no place in an assertion.
    assert_eq!(
        check(&auth, auth.authenticator_data(true)),
        Err(PasskeyError::AuthenticatorData)
    );
    let mut trailing = auth.authenticator_data(false);
    trailing.push(0);
    assert_eq!(check(&auth, trailing), Err(PasskeyError::AuthenticatorData));
    assert_eq!(
        check(&auth, auth.authenticator_data(false)[..36].to_vec()),
        Err(PasskeyError::AuthenticatorData)
    );
    // Extensions: a map is fine, a missing one is not.
    let mut extended = flagged(0x85);
    assert_eq!(
        check(&auth, extended.clone()),
        Err(PasskeyError::AuthenticatorData)
    );
    extended.extend_from_slice(&h("a0"));
    assert!(check(&auth, extended).is_ok());
    // Another relying party's hash.
    let mut foreign = auth.authenticator_data(false);
    foreign[..32].copy_from_slice(digest(&SHA256, b"example.com").as_ref());
    assert_eq!(check(&auth, foreign), Err(PasskeyError::RpIdHash));

    // A synced passkey keeps BE; its BS may come and go.
    let mut synced = SoftAuthenticator::es256(RP).synced();
    let synced_registration = registered(&mut synced);
    let synced_stored = stored_from(&synced_registration, 0);
    synced.backup_state = false;
    let assertion = synced.assert(&challenge, ORIGIN);
    assert_eq!(
        verify_assertion(
            &rp(),
            &challenge,
            &synced_stored,
            &assertion.response(),
            true
        ),
        Ok(VerifiedAssertion {
            sign_count: 0,
            backup_state: false
        })
    );
    synced.backup_eligible = false;
    let assertion = synced.assert(&challenge, ORIGIN);
    assert_eq!(
        verify_assertion(
            &rp(),
            &challenge,
            &synced_stored,
            &assertion.response(),
            true
        ),
        Err(PasskeyError::BackupFlags)
    );
}

#[test]
fn signatures_credentials_and_user_handles_are_checked() {
    let challenge = [11u8; 32];
    let mut auth = SoftAuthenticator::es256(RP);
    let registration = registered(&mut auth);
    let stored = stored_from(&registration, 0);
    let good = auth.assert(&challenge, ORIGIN);
    let check = |assertion: &Assertion| {
        verify_assertion(&rp(), &challenge, &stored, &assertion.response(), true)
    };
    assert!(check(&good).is_ok());

    let mut flipped = good.clone();
    flipped.signature[10] ^= 0x80;
    assert_eq!(check(&flipped), Err(PasskeyError::Signature));
    let empty = Assertion {
        signature: Vec::new(),
        ..good.clone()
    };
    assert_eq!(check(&empty), Err(PasskeyError::Signature));
    // Another key's signature over the same data.
    let stranger = SoftAuthenticator::es256(RP);
    let mut message = good.authenticator_data.clone();
    message.extend_from_slice(digest(&SHA256, &good.client_data_json).as_ref());
    let forged = Assertion {
        signature: stranger.sign(&message),
        ..good.clone()
    };
    assert_eq!(check(&forged), Err(PasskeyError::Signature));
    // The client data is covered by the signature too.
    let extra = format!(
        r#"{{"type":"webauthn.get","challenge":"{}","origin":"{ORIGIN}","crossOrigin":false,"extra":1}}"#,
        base64url(&challenge)
    );
    let swapped = Assertion {
        client_data_json: extra.into_bytes(),
        ..good.clone()
    };
    assert_eq!(check(&swapped), Err(PasskeyError::Signature));

    // The credential and the user handle must be the stored ones; a missing
    // handle is refused for discoverable sign-ins (`require_user_handle = true`)
    // and accepted when `allowCredentials` identified the credential (`false`).
    let other_id = Assertion {
        raw_id: vec![0; 16],
        ..good.clone()
    };
    assert_eq!(check(&other_id), Err(PasskeyError::CredentialId));
    let other_user = Assertion {
        user_handle: Some(b"someone else".to_vec()),
        ..good.clone()
    };
    assert_eq!(check(&other_user), Err(PasskeyError::UserHandle));
    assert_eq!(
        verify_assertion(&rp(), &challenge, &stored, &other_user.response(), false),
        Err(PasskeyError::UserHandle)
    );
    let no_handle = Assertion {
        user_handle: None,
        ..good.clone()
    };
    assert_eq!(check(&no_handle), Err(PasskeyError::UserHandle));
    assert!(verify_assertion(&rp(), &challenge, &stored, &no_handle.response(), false).is_ok());

    // A stored key of another algorithm than the row says, or a broken row.
    let mislabeled = StoredCredential {
        alg: COSE_ALG_EDDSA,
        ..stored
    };
    assert_eq!(
        verify_assertion(&rp(), &challenge, &mislabeled, &good.response(), true),
        Err(PasskeyError::Algorithm)
    );
    let broken = StoredCredential {
        public_key_cose: &[0xa0],
        ..stored
    };
    assert_eq!(
        verify_assertion(&rp(), &challenge, &broken, &good.response(), true),
        Err(PasskeyError::PublicKey)
    );
    // An Ed25519 signature checked as the ES256 key it is not.
    let ed = SoftAuthenticator::ed25519(RP);
    let ed_signed = Assertion {
        signature: ed.sign(&message),
        ..good
    };
    assert_eq!(check(&ed_signed), Err(PasskeyError::Signature));
}

#[test]
fn the_counter_rule_accepts_zero_and_refuses_going_back() {
    for (stored, received, accepted) in [
        (0, 0, true),
        (0, 1, true),
        (5, 6, true),
        (5, 5, false),
        (5, 0, false),
        (5, 4, false),
        (5, 1, false),
        (u32::MAX, u32::MAX - 1, false),
        (u32::MAX, u32::MAX, false),
    ] {
        assert_eq!(
            sign_count_accepted(stored, received),
            accepted,
            "{stored} -> {received}"
        );
    }
    assert_eq!(next_sign_count(5, 0), 5, "the high-water mark stays");
    assert_eq!(next_sign_count(5, 9), 9);
    assert_eq!(next_sign_count(0, 0), 0);

    let challenge = [12u8; 32];
    let mut auth = SoftAuthenticator::es256(RP);
    let registration = registered(&mut auth);
    auth.sign_count = 41;
    let assertion = auth.assert(&challenge, ORIGIN);
    assert_eq!(
        verify_assertion(
            &rp(),
            &challenge,
            &stored_from(&registration, 43),
            &assertion.response(),
            true,
        ),
        Err(PasskeyError::Counter),
        "42 after 43: a clone"
    );
    assert_eq!(
        verify_assertion(
            &rp(),
            &challenge,
            &stored_from(&registration, 42),
            &assertion.response(),
            true,
        ),
        Err(PasskeyError::Counter),
        "42 after 42: equal non-zero counter is refused"
    );
    assert!(
        verify_assertion(
            &rp(),
            &challenge,
            &stored_from(&registration, 41),
            &assertion.response(),
            true,
        )
        .is_ok()
    );
    auth.sign_count = 0;
    auth.counter_step = 0;
    let zero_after_nonzero = auth.assert(&challenge, ORIGIN);
    assert_eq!(
        verify_assertion(
            &rp(),
            &challenge,
            &stored_from(&registration, 42),
            &zero_after_nonzero.response(),
            true,
        ),
        Err(PasskeyError::Counter),
        "0 after 42 is refused"
    );
}

#[test]
fn cose_keys_outside_the_policy_are_refused() {
    let int = Value::Integer;
    let bytes = |n: usize| Value::Bytes(vec![7; n]);
    let key = |entries: Vec<(i128, Value)>| {
        cbor::encode(&Value::Map(
            entries.into_iter().map(|(k, v)| (int(k), v)).collect(),
        ))
    };
    let es256 = |crv: i128, x: usize, y: usize| {
        key(vec![
            (1, int(2)),
            (3, int(-7)),
            (-1, int(crv)),
            (-2, bytes(x)),
            (-3, bytes(y)),
        ])
    };
    let rsa_raw = |n: Vec<u8>, e: Vec<u8>| {
        key(vec![
            (1, int(3)),
            (3, int(-257)),
            (-1, Value::Bytes(n)),
            (-2, Value::Bytes(e)),
        ])
    };
    let rsa = |n: usize, e: usize| {
        let mut modulus = vec![7; n];
        if !modulus.is_empty() {
            modulus[0] = 0x80;
        }
        rsa_raw(modulus, vec![7; e])
    };
    assert_eq!(cose_key_algorithm(&es256(1, 32, 32)), Ok(COSE_ALG_ES256));
    assert_eq!(
        cose_key_algorithm(&key(vec![
            (1, int(1)),
            (3, int(-8)),
            (-1, int(6)),
            (-2, bytes(32))
        ])),
        Ok(COSE_ALG_EDDSA)
    );
    assert_eq!(cose_key_algorithm(&rsa(256, 3)), Ok(COSE_ALG_RS256));
    assert_eq!(
        cose_key_algorithm(&rsa_raw(vec![0x80; 256], vec![3])),
        Ok(COSE_ALG_RS256)
    );
    let mut mod_2049 = vec![0x01];
    mod_2049.extend_from_slice(&[0u8; 256]);
    assert_eq!(
        cose_key_algorithm(&rsa_raw(mod_2049, vec![0x01, 0x00, 0x01])),
        Ok(COSE_ALG_RS256)
    );
    // Leading zeros do not count toward the modulus.
    let mut padded = vec![0u8];
    padded.extend_from_slice(&[0x80; 256]);
    assert_eq!(
        cose_key_algorithm(&rsa_raw(padded, vec![7; 3])),
        Ok(COSE_ALG_RS256)
    );
    let mut short_2047 = vec![0xff; 256];
    short_2047[0] = 0x7f;
    let mut padded_2047 = vec![0u8];
    padded_2047.extend_from_slice(&short_2047);
    for (bad, error) in [
        // ES384, PS256, RS1, Ed448 under its own algorithm id.
        (
            key(vec![(1, int(2)), (3, int(-35)), (-1, int(2))]),
            PasskeyError::Algorithm,
        ),
        (
            key(vec![(1, int(3)), (3, int(-37))]),
            PasskeyError::Algorithm,
        ),
        (
            key(vec![(1, int(3)), (3, int(-65535))]),
            PasskeyError::Algorithm,
        ),
        (
            key(vec![(1, int(1)), (3, int(1 << 70))]),
            PasskeyError::Algorithm,
        ),
        (es256(2, 32, 32), PasskeyError::PublicKey),
        (es256(1, 31, 32), PasskeyError::PublicKey),
        (es256(1, 32, 33), PasskeyError::PublicKey),
        (
            key(vec![
                (1, int(2)),
                (3, int(-7)),
                (-1, int(1)),
                (-2, bytes(32)),
            ]),
            PasskeyError::PublicKey,
        ),
        // The algorithm and the key type disagree.
        (
            key(vec![
                (1, int(1)),
                (3, int(-7)),
                (-1, int(1)),
                (-2, bytes(32)),
                (-3, bytes(32)),
            ]),
            PasskeyError::PublicKey,
        ),
        // Ed448 is not Ed25519.
        (
            key(vec![
                (1, int(1)),
                (3, int(-8)),
                (-1, int(7)),
                (-2, bytes(57)),
            ]),
            PasskeyError::PublicKey,
        ),
        (rsa(128, 3), PasskeyError::PublicKey),
        (rsa(1025, 3), PasskeyError::PublicKey),
        (rsa_raw(short_2047, vec![3]), PasskeyError::PublicKey),
        (rsa_raw(padded_2047, vec![3]), PasskeyError::PublicKey),
        (rsa(256, 5), PasskeyError::PublicKey),
        (rsa(256, 0), PasskeyError::PublicKey),
        (rsa_raw(vec![0x80; 256], vec![1]), PasskeyError::PublicKey),
        (
            rsa_raw(vec![0x80; 256], vec![0, 1]),
            PasskeyError::PublicKey,
        ),
        (rsa_raw(vec![0x80; 256], vec![2]), PasskeyError::PublicKey),
        (rsa_raw(vec![0x80; 256], vec![4]), PasskeyError::PublicKey),
        (
            rsa_raw(vec![0x80; 256], vec![0, 2]),
            PasskeyError::PublicKey,
        ),
        (
            key(vec![(1, int(2)), (-1, int(1))]),
            PasskeyError::PublicKey,
        ),
        (key(vec![(3, int(-7))]), PasskeyError::PublicKey),
        (cbor::encode(&Value::Array(vec![])), PasskeyError::PublicKey),
        (vec![0xa1, 0x01], PasskeyError::PublicKey),
        (
            [es256(1, 32, 32), vec![0]].concat(),
            PasskeyError::PublicKey,
        ),
    ] {
        assert_eq!(
            cose_key_algorithm(&bad),
            Err(error),
            "{}",
            hex::encode(&bad)
        );
    }
}

// ─────────────── relying party settings ───────────────

#[test]
fn production_relying_party_settings_are_strict() {
    let prod =
        |rp_id: Option<&str>, origins: Option<&str>| RelyingParty::from_env(rp_id, origins, true);
    let ok = prod(
        Some(" Zetin.46hz.kr "),
        Some("https://zetin.46hz.kr:443, https://zetin.46hz.kr,,https://admin.zetin.46hz.kr:8443"),
    )
    .unwrap();
    assert_eq!(ok.rp_id(), "zetin.46hz.kr");
    assert_eq!(
        ok.origins(),
        &AllowedOrigins::Exact(vec![
            "https://zetin.46hz.kr".into(),
            "https://admin.zetin.46hz.kr:8443".into(),
        ])
    );
    assert!(ok.allows_origin("https://zetin.46hz.kr"));
    assert!(ok.allows_origin("https://admin.zetin.46hz.kr:8443"));
    for refused in [
        "https://zetin.46hz.kr:443",
        "https://zetin.46hz.kr/",
        "http://zetin.46hz.kr",
        "HTTPS://ZETIN.46HZ.KR",
        "https://46hz.kr",
        "https://localhost",
        "",
    ] {
        assert!(!ok.allows_origin(refused), "{refused}");
    }
    let origin = "https://zetin.46hz.kr";
    for (rp_id, origins, error) in [
        (None, Some(origin), RpConfigError::MissingRpId),
        (Some("  "), Some(origin), RpConfigError::MissingRpId),
        (Some("zetin.46hz.kr"), None, RpConfigError::MissingOrigins),
        (
            Some("zetin.46hz.kr"),
            Some(" , "),
            RpConfigError::MissingOrigins,
        ),
        (
            Some("localhost"),
            Some("https://localhost"),
            RpConfigError::LocalhostRpId,
        ),
        (
            Some("app.localhost"),
            Some("https://app.localhost"),
            RpConfigError::LocalhostRpId,
        ),
        (
            Some("intranet"),
            Some("https://intranet"),
            RpConfigError::InvalidRpId("intranet".into()),
        ),
        (
            Some("127.0.0.1"),
            Some("https://127.0.0.1"),
            RpConfigError::InvalidRpId("127.0.0.1".into()),
        ),
        (
            Some("https://zetin.46hz.kr"),
            Some(origin),
            RpConfigError::InvalidRpId("https://zetin.46hz.kr".into()),
        ),
        (
            Some("zetin..kr"),
            Some(origin),
            RpConfigError::InvalidRpId("zetin..kr".into()),
        ),
        (
            Some("-zetin.kr"),
            Some(origin),
            RpConfigError::InvalidRpId("-zetin.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("http://zetin.46hz.kr"),
            RpConfigError::InsecureOrigin("http://zetin.46hz.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://evil.kr"),
            RpConfigError::ForeignOrigin("https://evil.kr".into(), "zetin.46hz.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://xzetin.46hz.kr"),
            RpConfigError::ForeignOrigin("https://xzetin.46hz.kr".into(), "zetin.46hz.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://46hz.kr"),
            RpConfigError::ForeignOrigin("https://46hz.kr".into(), "zetin.46hz.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://zetin.46hz.kr/"),
            RpConfigError::InvalidOrigin("https://zetin.46hz.kr/".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://zetin.46hz.kr/admin"),
            RpConfigError::InvalidOrigin("https://zetin.46hz.kr/admin".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("zetin.46hz.kr"),
            RpConfigError::InvalidOrigin("zetin.46hz.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://zetin.46hz.kr:0"),
            RpConfigError::InvalidOrigin("https://zetin.46hz.kr:0".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://zetin.46hz.kr:99999"),
            RpConfigError::InvalidOrigin("https://zetin.46hz.kr:99999".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://user@zetin.46hz.kr"),
            RpConfigError::InvalidOrigin("https://user@zetin.46hz.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("ftp://zetin.46hz.kr"),
            RpConfigError::InvalidOrigin("ftp://zetin.46hz.kr".into()),
        ),
        (
            Some("zetin.46hz.kr"),
            Some("https://[::1]"),
            RpConfigError::InvalidOrigin("https://[::1]".into()),
        ),
    ] {
        assert_eq!(
            prod(rp_id, origins),
            Err(error.clone()),
            "{rp_id:?} {origins:?}"
        );
        // Every refusal reads as an operator message naming the variable.
        assert!(error.to_string().contains("HZ_WEBAUTHN_"), "{error}");
    }
}

#[test]
fn development_relying_party_settings_default_to_localhost() {
    let dev =
        |rp_id: Option<&str>, origins: Option<&str>| RelyingParty::from_env(rp_id, origins, false);
    let default = dev(None, None).unwrap();
    assert_eq!(default, RelyingParty::development());
    assert_eq!(default.rp_id(), "localhost");
    assert_eq!(default.origins(), &AllowedOrigins::AnyLocalhost);
    for allowed in [
        "http://localhost",
        "http://localhost:3000",
        "https://localhost:46046",
        "http://app.localhost:8080",
    ] {
        assert!(default.allows_origin(allowed), "{allowed}");
    }
    for refused in [
        "http://127.0.0.1:3000",
        "http://[::1]:3000",
        "http://localhost:3000/",
        "http://localhost:80",
        "http://LOCALHOST:3000",
        "https://example.org",
        "http://localhost.example.org",
        "file://localhost",
        "localhost:3000",
    ] {
        assert!(!default.allows_origin(refused), "{refused}");
    }
    assert_eq!(dev(Some("localhost"), None).unwrap(), default);
    // Another development name needs its origins (plain http is fine here).
    assert_eq!(
        dev(Some("dev.example"), None),
        Err(RpConfigError::MissingOrigins)
    );
    let lan = dev(Some("dev.example"), Some("http://dev.example:3000")).unwrap();
    assert!(lan.allows_origin("http://dev.example:3000"));
    assert!(!lan.allows_origin("http://localhost:3000"));
    // Origins alone keep the localhost id.
    let pinned = dev(None, Some("http://localhost:3000")).unwrap();
    assert_eq!(pinned.rp_id(), "localhost");
    assert!(pinned.allows_origin("http://localhost:3000"));
    assert!(!pinned.allows_origin("http://localhost:3001"));
    assert_eq!(
        dev(None, Some("http://127.0.0.1:3000")),
        Err(RpConfigError::InvalidOrigin("http://127.0.0.1:3000".into()))
    );
}

// ─────────────── challenges ───────────────

#[test]
fn challenges_are_signed_bound_and_short_lived() {
    let key = [46u8; 32];
    let now = DateTime::from_timestamp_millis(1_800_000_000_123).unwrap();
    let ttl = Duration::seconds(CHALLENGE_TTL_SECS);
    let challenge = issue_challenge(&key, ChallengePurpose::Enroll, b"account-1", now);
    assert_eq!(challenge.len(), CHALLENGE_BYTES);
    assert_ne!(
        challenge,
        issue_challenge(&key, ChallengePurpose::Enroll, b"account-1", now),
        "a fresh nonce every time"
    );
    let opened = open_challenge(
        &key,
        ChallengePurpose::Enroll,
        b"account-1",
        &challenge,
        now,
        ttl,
    )
    .unwrap();
    assert_eq!(opened.issued_at, now);
    assert_eq!(opened.expires_at, now + ttl);
    assert_eq!(opened.nonce, challenge[9..25]);
    let open = |key: &[u8], purpose, context: &[u8], challenge: &[u8], at| {
        open_challenge(key, purpose, context, challenge, at, ttl)
    };
    // Another key, purpose or context.
    assert_eq!(
        open(
            &[47; 32],
            ChallengePurpose::Enroll,
            b"account-1",
            &challenge,
            now
        ),
        Err(PasskeyError::Challenge)
    );
    for purpose in [ChallengePurpose::Login, ChallengePurpose::AddPasskey] {
        assert_eq!(
            open(&key, purpose, b"account-1", &challenge, now),
            Err(PasskeyError::Challenge)
        );
    }
    assert_eq!(
        open(
            &key,
            ChallengePurpose::Enroll,
            b"account-2",
            &challenge,
            now
        ),
        Err(PasskeyError::Challenge)
    );
    assert_eq!(
        open(&key, ChallengePurpose::Enroll, b"", &challenge, now),
        Err(PasskeyError::Challenge)
    );
    // Any changed byte, any other length.
    for i in 0..challenge.len() {
        let mut bad = challenge.clone();
        bad[i] ^= 0x01;
        assert_eq!(
            open(&key, ChallengePurpose::Enroll, b"account-1", &bad, now),
            Err(PasskeyError::Challenge),
            "byte {i}"
        );
    }
    for bad in [
        &challenge[..CHALLENGE_BYTES - 1],
        &[challenge.as_slice(), &[0]].concat(),
        &[][..],
    ] {
        assert_eq!(
            open(&key, ChallengePurpose::Enroll, b"account-1", bad, now),
            Err(PasskeyError::Challenge)
        );
    }
    // Short-lived: refused from the moment it is `ttl` old.
    let just_before = now + ttl - Duration::milliseconds(1);
    assert!(
        open(
            &key,
            ChallengePurpose::Enroll,
            b"account-1",
            &challenge,
            just_before
        )
        .is_ok()
    );
    assert_eq!(
        open(
            &key,
            ChallengePurpose::Enroll,
            b"account-1",
            &challenge,
            now + ttl
        ),
        Err(PasskeyError::ChallengeExpired)
    );
    // Issued by a clock a little ahead is fine, far ahead is not.
    let early = now - Duration::seconds(59);
    assert!(
        open(
            &key,
            ChallengePurpose::Enroll,
            b"account-1",
            &challenge,
            early
        )
        .is_ok()
    );
    let too_early = now - Duration::seconds(61);
    assert_eq!(
        open(
            &key,
            ChallengePurpose::Enroll,
            b"account-1",
            &challenge,
            too_early
        ),
        Err(PasskeyError::Challenge)
    );
    // The challenge a client answered, read back from its client data.
    let client_data = client_data_json(CEREMONY_GET, &challenge, ORIGIN);
    assert_eq!(client_data_challenge(&client_data).unwrap(), challenge);
    assert_eq!(client_data_challenge(b"{}"), Err(PasskeyError::ClientData));
    assert_eq!(
        client_data_challenge(br#"{"type":"webauthn.get","challenge":"*","origin":"x"}"#),
        Err(PasskeyError::Challenge)
    );
}

#[test]
fn errors_have_stable_distinct_codes() {
    let all = [
        PasskeyError::ClientData,
        PasskeyError::CeremonyType,
        PasskeyError::Challenge,
        PasskeyError::ChallengeExpired,
        PasskeyError::Origin,
        PasskeyError::CrossOrigin,
        PasskeyError::AttestationObject,
        PasskeyError::AuthenticatorData,
        PasskeyError::RpIdHash,
        PasskeyError::UserPresence,
        PasskeyError::UserVerification,
        PasskeyError::BackupFlags,
        PasskeyError::NoCredential,
        PasskeyError::CredentialId,
        PasskeyError::PublicKey,
        PasskeyError::Algorithm,
        PasskeyError::Signature,
        PasskeyError::Counter,
        PasskeyError::UserHandle,
    ];
    let codes: std::collections::HashSet<_> = all.iter().map(|e| e.code()).collect();
    assert_eq!(codes.len(), all.len());
    for code in codes {
        assert!(
            code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{code}"
        );
    }
    assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    assert_eq!(from_base64url("-_8"), Some(vec![0xfb, 0xff]));
    assert_eq!(from_base64url("-_8="), None, "no padding");
    assert_eq!(from_base64url("+/8"), None, "not the standard alphabet");
    assert_eq!(SUPPORTED_ALGORITHMS, [-7, -8, -257]);
}
