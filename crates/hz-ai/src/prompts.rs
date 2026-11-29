//! Verbatim prompt composition and structured-output schemas (spec §6).
//!
//! These strings are model instructions, not user-facing copy. The only
//! user-visible strings the model is asked to echo (reframing labels) are the
//! v0.2.2 values; there are no locale keys for them yet.

use hz_core::ai::{CoachReplyInput, ResonanceMatchInput, WritingSparksInput};
use serde_json::Value;

use crate::config::{Provider, ResolvedConfig};

/// A JSON schema kept as its exact compact `JSON.stringify` text so the
/// OpenAI system message is byte-identical to v0.2.2.
#[derive(Debug, Clone, Copy)]
pub struct Schema {
    pub name: &'static str,
    pub compact: &'static str,
}

impl Schema {
    pub fn value(&self) -> Value {
        serde_json::from_str(self.compact).expect("embedded schema is valid JSON")
    }
}

pub const PROCESS_LETTER_SCHEMA: Schema = Schema {
    name: "process_letter",
    compact: r#"{"type":"object","properties":{"processedText":{"type":"string"},"emotionTags":{"type":"array","items":{"type":"string"}},"situationTags":{"type":"array","items":{"type":"string"}},"desiredReplyType":{"type":"string","enum":["COMFORT","ADVICE","SIMILAR_EXPERIENCES","JUST_BEING_HEARD"]},"anonymization":{"type":"object","properties":{"text":{"type":"string"},"flaggedTerms":{"type":"array","items":{"type":"string"}}},"required":["text","flaggedTerms"],"additionalProperties":false},"risk":{"type":"object","properties":{"level":{"type":"string","enum":["NORMAL","SENSITIVE","HIGH","BLOCKED"]},"reasons":{"type":"array","items":{"type":"string"}},"peerSafe":{"type":"boolean"},"supportMessage":{"type":"string"}},"required":["level","reasons","peerSafe"],"additionalProperties":false}},"required":["processedText","emotionTags","situationTags","desiredReplyType","anonymization","risk"],"additionalProperties":false}"#,
};

pub const COACH_REPLY_SCHEMA: Schema = Schema {
    name: "coach_reply",
    compact: r#"{"type":"object","properties":{"coachedText":{"type":"string"},"flags":{"type":"array","items":{"type":"string"}},"suggestions":{"type":"array","items":{"type":"string"}},"reframings":{"type":"array","items":{"type":"object","properties":{"label":{"type":"string"},"text":{"type":"string"},"tone":{"type":"string","enum":["warm","listening","grounding"]}},"required":["label","text","tone"],"additionalProperties":false}},"metrics":{"type":"object","properties":{"empathy":{"type":"number"},"gentleness":{"type":"number"},"nonJudgmental":{"type":"number"}},"required":["empathy","gentleness","nonJudgmental"],"additionalProperties":false}},"required":["coachedText","flags","suggestions","reframings","metrics"],"additionalProperties":false}"#,
};

pub const CLASSIFY_RISK_SCHEMA: Schema = Schema {
    name: "classify_risk",
    compact: r#"{"type":"object","properties":{"level":{"type":"string","enum":["NORMAL","SENSITIVE","HIGH","BLOCKED"]},"reasons":{"type":"array","items":{"type":"string"}},"peerSafe":{"type":"boolean"},"supportMessage":{"type":"string"}},"required":["level","reasons","peerSafe"],"additionalProperties":false}"#,
};

pub const ANONYMIZE_SCHEMA: Schema = Schema {
    name: "anonymize",
    compact: r#"{"type":"object","properties":{"text":{"type":"string"},"flaggedTerms":{"type":"array","items":{"type":"string"}}},"required":["text","flaggedTerms"],"additionalProperties":false}"#,
};

pub const WRITING_SPARKS_SCHEMA: Schema = Schema {
    name: "writing_sparks",
    compact: r#"{"type":"object","properties":{"sparks":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"text":{"type":"string"},"prompt":{"type":"string"}},"required":["id","text","prompt"],"additionalProperties":false}},"suggestedEmotionTags":{"type":"array","items":{"type":"string"}}},"required":["sparks","suggestedEmotionTags"],"additionalProperties":false}"#,
};

pub const RESONANCE_MATCH_SCHEMA: Schema = Schema {
    name: "resonance_match",
    compact: r#"{"type":"object","properties":{"recommendedLetterIds":{"type":"array","items":{"type":"string"}},"matchReasons":{"type":"object","additionalProperties":{"type":"string"}}},"required":["recommendedLetterIds","matchReasons"],"additionalProperties":false}"#,
};

pub const TEST_CONNECTION_SCHEMA: Schema = Schema {
    name: "test_connection",
    compact: r#"{"type":"object","properties":{"status":{"type":"string"},"message":{"type":"string"}},"required":["status","message"],"additionalProperties":false}"#,
};

/// A composed request: system instruction + user input + schema.
#[derive(Debug, Clone)]
pub struct Prompt {
    pub system_instruction: String,
    pub user_input: String,
    pub schema: Schema,
}

/// Spec §6.1.
pub fn build_system_instruction(
    cfg: &ResolvedConfig,
    function_directives: &str,
    output_contract: &str,
) -> String {
    let mut sections = Vec::new();
    let base = cfg.system_prompt.trim();
    if !base.is_empty() {
        sections.push(format!("[System Initial Prompt]\n{base}"));
    }
    let directives = function_directives.trim();
    if !directives.is_empty() {
        sections.push(format!("[Function Directives]\n{directives}"));
    }
    let contract = output_contract.trim();
    if !contract.is_empty() {
        sections.push(format!("[Structured Output Contract]\n{contract}"));
    }
    sections.join("\n\n")
}

pub fn process_letter(
    cfg: &ResolvedConfig,
    text: &str,
    language: &str,
    preferred_reply_type: &str,
    enable_anonymization: bool,
    enable_risk_safety: bool,
) -> Prompt {
    let mut directives = Vec::new();
    if enable_anonymization {
        directives.push(format!(
            "[Anonymization & PII Scrubbing]\n{}",
            cfg.prompt_anonymization
        ));
    } else {
        directives.push(
            "[Anonymization Disabled]\nPreserve original text without redacting names or contact details; return empty flaggedTerms."
                .to_owned(),
        );
    }
    if enable_risk_safety {
        directives.push(format!(
            "[Risk & Safety Triage]\n{}",
            cfg.prompt_risk_safety
        ));
    } else {
        directives.push(
            "[Risk Triage Disabled]\nSet risk.level to NORMAL, reasons to [], and peerSafe to true."
                .to_owned(),
        );
    }
    let contract = format!(
        "Analyze the incoming anonymous letter.\n\
IMPORTANT: Write \"processedText\", \"anonymization.text\", and \"risk.supportMessage\" in the exact language specified by Language ({language}).\n\
However, \"emotionTags\" and \"situationTags\" MUST use canonical lowercase English slugs from the allowed sets below:\n\
- emotionTags: 1-3 slugs from [lonely, anxious, sad, overwhelmed, ashamed, angry, uncertain, tired, seeking_comfort, comfort, reflective, self_compassion, burnout, grief, hopeful]\n\
- situationTags: 1-3 slugs from [work, family, relationship, school, health, friendship, life, career, future, self]\n\
- desiredReplyType: one of [COMFORT, ADVICE, SIMILAR_EXPERIENCES, JUST_BEING_HEARD]"
    );
    Prompt {
        system_instruction: build_system_instruction(cfg, &directives.join("\n\n"), &contract),
        user_input: format!(
            "Language: {language}\nPreferred Reply Type: {preferred_reply_type}\nRaw Letter:\n{text}"
        ),
        schema: PROCESS_LETTER_SCHEMA,
    }
}

/// Locale keys of the three reframing labels (warm, listening, grounding).
pub const COACH_LABEL_KEYS: [&str; 3] = [
    "ai.coach.label.warm",
    "ai.coach.label.listening",
    "ai.coach.label.grounding",
];

/// Reframing labels the model is asked to use (v0.2.2 rule: `debug` and
/// anything not `ko*` / `zh*` get English, an empty language gets Korean).
pub fn coach_labels(language: &str) -> [String; 3] {
    let lower = language.to_lowercase();
    let locale = if language.is_empty() || lower.starts_with("ko") {
        "ko_KR"
    } else if lower.starts_with("zh") {
        "zh_CN"
    } else {
        "en_US"
    };
    COACH_LABEL_KEYS.map(|key| hz_core::i18n::t(locale, key))
}

pub fn coach_reply(cfg: &ResolvedConfig, input: &CoachReplyInput) -> Prompt {
    let [warm, listen, ground] = coach_labels(&input.language);
    let desired = input.desired_reply_type.as_str();
    let language = &input.language;
    let contract = format!(
        "Review the peer's draft reply to ensure it is supportive, non-judgmental, and respects the writer's desired reply type ({desired}).\n\
IMPORTANT: Write \"coachedText\", all items in \"suggestions\", and all \"reframings[].text\" in the language specified by Language ({language}).\n\
Keep \"flags\" as canonical lowercase slugs from: judgmental, too_advice_heavy, invalidating, centers_responder.\n\
Provide 3 reframings with labels \"{warm}\" (tone: \"warm\"), \"{listen}\" (tone: \"listening\"), and \"{ground}\" (tone: \"grounding\"), plus metrics {{ empathy, gentleness, nonJudgmental }} from 0 to 100."
    );
    Prompt {
        system_instruction: build_system_instruction(cfg, &cfg.prompt_reply_coach, &contract),
        user_input: format!(
            "Letter excerpt:\n{}\n\nDesired Reply Type: {desired}\nLanguage: {language}\n\nDraft Reply:\n{}",
            input.letter_text, input.reply_text
        ),
        schema: COACH_REPLY_SCHEMA,
    }
}

pub fn classify_risk(cfg: &ResolvedConfig, text: &str, language: &str) -> Prompt {
    let contract = format!(
        "Classify incoming text into: NORMAL, SENSITIVE, HIGH, or BLOCKED.\n\
Write \"reasons\" and \"supportMessage\" in the language specified by Language ({language})."
    );
    Prompt {
        system_instruction: build_system_instruction(cfg, &cfg.prompt_risk_safety, &contract),
        user_input: format!("Language: {language}\nText:\n{text}"),
        schema: CLASSIFY_RISK_SCHEMA,
    }
}

pub fn anonymize(cfg: &ResolvedConfig, text: &str, language: &str) -> Prompt {
    Prompt {
        system_instruction: build_system_instruction(
            cfg,
            &cfg.prompt_anonymization,
            "Remove personally identifiable information (PII) from the text and list detected PII types in \"flaggedTerms\".",
        ),
        user_input: format!("Language: {language}\nText:\n{text}"),
        schema: ANONYMIZE_SCHEMA,
    }
}

pub fn writing_sparks(cfg: &ResolvedConfig, input: &WritingSparksInput) -> Prompt {
    let language = &input.language;
    let contract = format!(
        "Generate 3 gentle, evocative first sentences in \"sparks\" ({{ id, text, prompt }}) in Language ({language}).\n\
Keep \"suggestedEmotionTags\" as canonical lowercase slugs from: lonely, anxious, sad, overwhelmed, ashamed, angry, uncertain, tired, seeking_comfort, comfort, reflective, self_compassion."
    );
    Prompt {
        system_instruction: build_system_instruction(cfg, &cfg.prompt_writing_sparks, &contract),
        user_input: format!(
            "Language: {language}\nMood hint: {}\nSeed text if any: {}",
            input.mood.as_deref().unwrap_or("lonely"),
            input.seed_text.as_deref().unwrap_or_default()
        ),
        schema: WRITING_SPARKS_SCHEMA,
    }
}

pub fn resonance_match(cfg: &ResolvedConfig, input: &ResonanceMatchInput) -> Prompt {
    let lang = input.language.as_deref().unwrap_or("ko_KR");
    let letters =
        serde_json::to_string_pretty(&input.available_letters).unwrap_or_else(|_| "[]".into());
    Prompt {
        system_instruction: build_system_instruction(
            cfg,
            &cfg.prompt_resonance_match,
            &format!(
                "Pick the letter IDs that best resonate with the responder's preference and write all \"matchReasons\" values in {lang}."
            ),
        ),
        user_input: format!(
            "Language: {lang}\nResponder preference: {}\nAvailable Letters:\n{letters}",
            input.responder_preference.as_str()
        ),
        schema: RESONANCE_MATCH_SCHEMA,
    }
}

pub fn test_connection(cfg: &ResolvedConfig, provider: Provider) -> Prompt {
    let label = provider.label();
    Prompt {
        system_instruction: build_system_instruction(
            cfg,
            "Verify connectivity for 46Hz emotional support middleware.",
            &format!(r#"Return JSON: {{"status": "ok", "message": "46Hz {label} ready"}}"#),
        ),
        user_input: format!("Ping 46Hz {label} health check."),
        schema: TEST_CONNECTION_SCHEMA,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AiEnv;
    use hz_core::ai::ResonanceCandidate;
    use hz_core::domain::ReplyType;
    use hz_core::settings::EditableSystemSettings;

    fn cfg() -> ResolvedConfig {
        ResolvedConfig::resolve(&EditableSystemSettings::factory(), &AiEnv::new(), None)
    }

    #[test]
    fn schemas_parse_and_keep_compact_form() {
        for schema in [
            PROCESS_LETTER_SCHEMA,
            COACH_REPLY_SCHEMA,
            CLASSIFY_RISK_SCHEMA,
            ANONYMIZE_SCHEMA,
            WRITING_SPARKS_SCHEMA,
            RESONANCE_MATCH_SCHEMA,
            TEST_CONNECTION_SCHEMA,
        ] {
            let v = schema.value();
            assert_eq!(v["type"], "object", "{}", schema.name);
            assert!(!schema.compact.contains(' '), "{}", schema.name);
        }
    }

    #[test]
    fn process_letter_system_instruction_is_byte_exact() {
        let p = process_letter(&cfg(), "x", "en_US", "COMFORT", true, true);
        let expected = "[System Initial Prompt]\nYou are an empathetic, trauma-informed, and non-judgmental emotional support companion for an anonymous letter service. You protect user privacy by strictly scrubbing personal identifiers (Zero PII), evaluate safety with utmost care, and offer gentle, warm, and authentic support without clinical preachiness or generic platitudes.\n\n[Function Directives]\n[Anonymization & PII Scrubbing]\nStrictly scrub all Personally Identifiable Information (Zero PII) including legal names, phone numbers, emails, resident registration numbers, bank accounts, messenger IDs, and exact addresses while preserving the writer's authentic emotional voice.\n\n[Risk & Safety Triage]\nEvaluate incoming letters for acute self-harm, suicide intent, violence, or severe trauma. Classify strictly into NORMAL (peer-safe everyday distress), SENSITIVE (trauma/abuse needing moderator care), HIGH (acute self-harm/crisis), or BLOCKED (threats/violence), and provide warm crisis support guidance when risk is elevated.\n\n[Structured Output Contract]\nAnalyze the incoming anonymous letter.\nIMPORTANT: Write \"processedText\", \"anonymization.text\", and \"risk.supportMessage\" in the exact language specified by Language (en_US).\nHowever, \"emotionTags\" and \"situationTags\" MUST use canonical lowercase English slugs from the allowed sets below:\n- emotionTags: 1-3 slugs from [lonely, anxious, sad, overwhelmed, ashamed, angry, uncertain, tired, seeking_comfort, comfort, reflective, self_compassion, burnout, grief, hopeful]\n- situationTags: 1-3 slugs from [work, family, relationship, school, health, friendship, life, career, future, self]\n- desiredReplyType: one of [COMFORT, ADVICE, SIMILAR_EXPERIENCES, JUST_BEING_HEARD]";
        assert_eq!(p.system_instruction, expected);
        assert_eq!(
            p.user_input,
            "Language: en_US\nPreferred Reply Type: COMFORT\nRaw Letter:\nx"
        );
        let off = process_letter(&cfg(), "x", "ko_KR", "ADVICE", false, false);
        assert!(
            off.system_instruction
                .contains("[Anonymization Disabled]\nPreserve original text")
        );
        assert!(
            off.system_instruction
                .contains("[Risk Triage Disabled]\nSet risk.level to NORMAL")
        );
    }

    #[test]
    fn coach_labels_follow_language() {
        assert_eq!(coach_labels("ko_KR")[0], "온화한 공감");
        assert_eq!(coach_labels("")[1], "경청 중심");
        assert_eq!(coach_labels("zh_CN")[2], "从容支持");
        assert_eq!(coach_labels("debug")[0], "Gentle Empathy");
        assert_eq!(coach_labels("en_US")[2], "Calm Grounding");
        let p = coach_reply(
            &cfg(),
            &CoachReplyInput {
                letter_text: "L".into(),
                reply_text: "R".into(),
                desired_reply_type: ReplyType::Comfort,
                language: "en_US".into(),
            },
        );
        assert!(p.system_instruction.contains(
            "Provide 3 reframings with labels \"Gentle Empathy\" (tone: \"warm\"), \"Deep Listening\" (tone: \"listening\"), and \"Calm Grounding\" (tone: \"grounding\"), plus metrics { empathy, gentleness, nonJudgmental } from 0 to 100."
        ));
        assert_eq!(
            p.user_input,
            "Letter excerpt:\nL\n\nDesired Reply Type: COMFORT\nLanguage: en_US\n\nDraft Reply:\nR"
        );
    }

    #[test]
    fn sparks_and_resonance_user_inputs() {
        let p = writing_sparks(
            &cfg(),
            &WritingSparksInput {
                mood: None,
                seed_text: None,
                language: "ko_KR".into(),
            },
        );
        assert_eq!(
            p.user_input,
            "Language: ko_KR\nMood hint: lonely\nSeed text if any: "
        );
        let p = writing_sparks(
            &cfg(),
            &WritingSparksInput {
                mood: Some(String::new()),
                seed_text: Some("seed".into()),
                language: "en_US".into(),
            },
        );
        assert_eq!(
            p.user_input,
            "Language: en_US\nMood hint: \nSeed text if any: seed"
        );
        let r = resonance_match(
            &cfg(),
            &ResonanceMatchInput {
                responder_preference: ReplyType::Advice,
                language: None,
                available_letters: vec![ResonanceCandidate {
                    id: "l1".into(),
                    emotion_tags: vec!["sad".into()],
                    situation_tags: vec![],
                    desired_reply_type: ReplyType::Comfort,
                }],
            },
        );
        assert_eq!(
            r.user_input,
            "Language: ko_KR\nResponder preference: ADVICE\nAvailable Letters:\n[\n  {\n    \"id\": \"l1\",\n    \"emotionTags\": [\n      \"sad\"\n    ],\n    \"situationTags\": [],\n    \"desiredReplyType\": \"COMFORT\"\n  }\n]"
        );
        assert!(
            r.system_instruction
                .ends_with("write all \"matchReasons\" values in ko_KR.")
        );
    }

    #[test]
    fn test_connection_prompt() {
        let p = test_connection(&cfg(), Provider::Gemini);
        assert!(p.system_instruction.ends_with(
            "[Structured Output Contract]\nReturn JSON: {\"status\": \"ok\", \"message\": \"46Hz Native Gemini Interactions API ready\"}"
        ));
        assert_eq!(
            p.user_input,
            "Ping 46Hz Native Gemini Interactions API health check."
        );
    }
}
