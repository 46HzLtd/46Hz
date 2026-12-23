//! Cross-client parity: asserts the offline safety net on every vector of
//! `shared/fixtures/offline-safety-vectors.json`. The MAUI client's
//! `OfflineSafetyPreview` is asserted on the same file (`apps/native/tests`), so a
//! change to a rule must update the vectors and both ports together.

use hz_ai::{anonymize_offline, screen_reply_risk_level, screen_risk_level};
use hz_core::domain::RiskLevel;
use serde_json::Value;

const VECTORS: &str = include_str!("../../../shared/fixtures/offline-safety-vectors.json");

/// Every rule family the vectors must cover (by `id` prefix).
const REQUIRED_FAMILIES: &[&str] = &[
    "phone.",
    "email.",
    "rrn.",
    "national-id.",
    "card.",
    "account.",
    "messenger.",
    "name.",
    "address.",
    "benign.",
    "risk.high.",
    "risk.threat.",
    "risk.sensitive.",
    "risk.normal.",
];

fn wire(level: Option<RiskLevel>) -> &'static str {
    match level {
        None | Some(RiskLevel::Normal) => "NORMAL",
        Some(RiskLevel::Sensitive) => "SENSITIVE",
        Some(RiskLevel::High) => "HIGH",
        Some(RiskLevel::Blocked) => "BLOCKED",
    }
}

fn field<'a>(vector: &'a Value, name: &str) -> &'a str {
    vector[name]
        .as_str()
        .unwrap_or_else(|| panic!("vector {vector} lacks string field {name}"))
}

#[test]
fn hz_ai_matches_every_shared_offline_safety_vector() {
    let root: Value = serde_json::from_str(VECTORS).expect("vectors file is valid JSON");
    let vectors = root["vectors"].as_array().expect("vectors array");
    assert!(
        vectors.len() >= 60,
        "expected at least 60 vectors, got {}",
        vectors.len()
    );

    let mut ids = std::collections::HashSet::new();
    let mut failures = Vec::new();
    for vector in vectors {
        let id = field(vector, "id");
        assert!(ids.insert(id.to_owned()), "duplicate vector id {id}");
        let text = field(vector, "text");
        let language = field(vector, "language");
        let expect_risk = field(vector, "expectRisk");
        let expect_redacted = field(vector, "expectRedacted");
        let expect_pii: Vec<&str> = vector["expectPii"]
            .as_array()
            .unwrap_or_else(|| panic!("{id}: expectPii must be an array"))
            .iter()
            .map(|v| v.as_str().expect("expectPii entries are strings"))
            .collect();

        let anonymized = anonymize_offline(text, language);
        let risk = wire(screen_risk_level(text));
        if anonymized.text != expect_redacted {
            failures.push(format!(
                "{id}: redacted {:?}, expected {expect_redacted:?}",
                anonymized.text
            ));
        }
        if anonymized.flagged_terms != expect_pii {
            failures.push(format!(
                "{id}: pii {:?}, expected {expect_pii:?}",
                anonymized.flagged_terms
            ));
        }
        if risk != expect_risk {
            failures.push(format!("{id}: risk {risk}, expected {expect_risk}"));
        }
        // Only a person rejects a letter; a reply that threatens is rejected.
        let reply = wire(screen_reply_risk_level(text));
        if risk == "BLOCKED" || (id.starts_with("risk.threat.") && reply != "BLOCKED") {
            failures.push(format!("{id}: letter {risk}, reply {reply}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );

    for family in REQUIRED_FAMILIES {
        assert!(
            ids.iter().any(|id| id.starts_with(family)),
            "no vector covers {family}"
        );
    }
}
