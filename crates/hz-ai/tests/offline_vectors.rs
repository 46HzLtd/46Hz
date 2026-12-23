//! Spec §12.1 / §12.2 / §12.7 offline vectors (v0.2.2 `offline-pii.test.ts`,
//! `offline-risk.test.ts`, `verify_backend`).

use hz_ai::offline::offline_locale;
use hz_ai::offline::screen_reply_risk_offline;
use hz_ai::{
    anonymize_offline, assess_risk_offline, fail_safe_risk, held_for_review_risk,
    screen_reply_risk_level, screen_risk_level, screen_risk_offline,
};
use hz_core::domain::RiskLevel;

fn has_digit_run(text: &str, n: usize) -> bool {
    let mut run = 0;
    for c in text.chars() {
        if c.is_ascii_digit() {
            run += 1;
            if run >= n {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

#[test]
fn p1_korean_and_international_phones() {
    let r = anonymize_offline(
        "010-1234-5678, 01098765432, 02-123-4567, +82 10-1234-5678",
        "ko_KR",
    );
    assert_eq!(
        r.text,
        "[연락처 비공개], [연락처 비공개], [연락처 비공개], [연락처 비공개]"
    );
    assert!(!has_digit_run(&r.text, 3));
    assert_eq!(r.text.matches("[연락처 비공개]").count(), 4);
    assert_eq!(r.flagged_terms, vec!["phone number"]);
}

#[test]
fn p2_chinese_phone_and_national_id() {
    let r = anonymize_offline("我的手机 138 1234 5678，身份证 11010519900307123X", "zh_CN");
    assert!(r.text.contains("[已隐藏电话]"), "{}", r.text);
    assert!(r.text.contains("[已隐藏证件号]"), "{}", r.text);
    assert_eq!(r.flagged_terms, vec!["national ID", "phone number"]);
}

#[test]
fn p3_resident_registration_number() {
    let r = anonymize_offline("주민번호 900101-1234567 입니다", "ko_KR");
    assert!(r.text.contains("[식별번호 비공개]"));
    assert_eq!(r.flagged_terms, vec!["resident registration number"]);
}

#[test]
fn p4_card_and_bank_accounts() {
    let r = anonymize_offline(
        "카드 1234-5678-9012-3456 / 110-123-456789 / 계좌번호는 12345678901234",
        "ko_KR",
    );
    assert_eq!(
        r.text,
        "카드 [카드번호 비공개] / [계좌번호 비공개] / 계좌번호는 [계좌번호 비공개]"
    );
    assert!(!has_digit_run(&r.text, 6));
    assert!(r.flagged_terms.contains(&"card number".to_owned()));
    assert!(r.flagged_terms.contains(&"bank account".to_owned()));
}

#[test]
fn p5_email() {
    assert_eq!(
        anonymize_offline("mail me: jane.doe@example.com", "en_US").text,
        "mail me: [email removed]"
    );
    assert_eq!(
        anonymize_offline("MAIL: JANE.DOE@EXAMPLE.COM", "en_US").text,
        "MAIL: [email removed]"
    );
}

#[test]
fn p6_p7_messenger_handles() {
    let r = anonymize_offline("카톡 아이디는 hello_123", "ko_KR");
    assert_eq!(r.text, "카톡 [메신저 아이디 비공개]");
    assert_eq!(r.flagged_terms, vec!["messaging handle"]);
    assert_eq!(
        anonymize_offline("Telegram: jane_doe99", "en_US").text,
        "Telegram [messenger ID removed]"
    );
    // Quirks preserved: platform words match inside other words.
    assert_eq!(
        anonymize_offline("온라인: abcd", "ko_KR").text,
        "온라인 [메신저 아이디 비공개]"
    );
    assert_eq!(
        anonymize_offline("Line identity", "en_US").text,
        "Line [messenger ID removed]"
    );
}

#[test]
fn p8_ordinary_line_is_untouched() {
    let r = anonymize_offline("The Line from that song stuck with me", "en_US");
    assert_eq!(r.text, "The Line from that song stuck with me");
    assert!(r.flagged_terms.is_empty());
}

#[test]
fn p9_to_p12_self_introduced_names() {
    assert_eq!(
        anonymize_offline("제 이름은 홍길동입니다.", "ko_KR").text,
        "제 이름은 [이름 비공개]입니다."
    );
    assert_eq!(
        anonymize_offline("저는 김철수라고 해요", "ko_KR").text,
        "저는 [이름 비공개]라고 해요"
    );
    assert_eq!(
        anonymize_offline("My name is Jane Doe and I am tired.", "en_US").text,
        "My name is [name removed] and I am tired."
    );
    assert_eq!(
        anonymize_offline("我叫李明，今年二十五岁", "zh_CN").text,
        "我叫[已隐藏姓名]，今年二十五岁"
    );
    // Single capitalised word after "I am" is not a name.
    assert_eq!(anonymize_offline("I am Jane", "en_US").text, "I am Jane");
    assert_eq!(
        anonymize_offline("I am Jane Doe", "en_US").text,
        "I am [name removed]"
    );
}

#[test]
fn p13_p14_benign_text_is_unchanged() {
    for text in [
        "저는 학생입니다. 요즘 많이 지쳤어요.",
        "I am so tired lately and my name is not important.",
        "我是学生，最近很累。",
        "2024-10-30 오늘은 날씨가 좋았어요.",
        "오늘은 조금 외로워요.",
    ] {
        let r = anonymize_offline(text, "ko_KR");
        assert_eq!(r.text, text);
        assert!(r.flagged_terms.is_empty(), "{text}: {:?}", r.flagged_terms);
    }
}

#[test]
fn verify_backend_vector() {
    let r = anonymize_offline(
        "I feel so lonely and burned out at work lately. Call me at 555-123-4567 or email me at user@test.com. My name is Alex Stone.",
        "en_US",
    );
    assert_eq!(
        r.text,
        "I feel so lonely and burned out at work lately. Call me at [phone removed] or email me at [email removed]. My name is [name removed]."
    );
    assert_eq!(
        r.flagged_terms,
        vec!["email address", "phone number", "possible name"]
    );
}

#[test]
fn fullwidth_digits_at_sign_and_unicode_dashes_are_redacted() {
    // v0.2.2 left these alone (JS \d is ASCII-only); IMEs in full-width mode
    // produce them, so the offline net folds them before matching.
    for (text, expected) in [
        ("０１０-１２３４-５６７８", "[연락처 비공개]"),
        ("010－1234－5678", "[연락처 비공개]"),
        ("010–1234–5678", "[연락처 비공개]"),
        ("010—1234—5678", "[연락처 비공개]"),
        ("0\u{200B}10-1234-5678", "[연락처 비공개]"),
        ("jane＠example.com", "[이메일 비공개]"),
    ] {
        let r = anonymize_offline(text, "ko_KR");
        assert_eq!(r.text, expected, "{text}");
        assert!(!r.flagged_terms.is_empty(), "{text}");
    }
    let r = anonymize_offline("我的手机１３８１２３４５６７８", "zh_CN");
    assert_eq!(r.text, "我的手机[已隐藏电话]");
    // Text outside the redacted span is kept as written (not folded).
    let r = anonymize_offline("Ｈｅｌｌｏ， 電話 ０１０-１２３４-５６７８ ’ok’", "en_US");
    assert_eq!(r.text, "Ｈｅｌｌｏ， 電話 [phone removed] ’ok’");
}

#[test]
fn card_numbers_without_separators_or_after_keywords() {
    for (text, expected) in [
        ("카드번호 1234567890123456", "카드번호 [카드번호 비공개]"),
        (
            "card number 4111111111111111",
            "card number [card number removed]",
        ),
        (
            "4111111111111111 is my card",
            "[card number removed] is my card",
        ),
        ("amex 378282246310005", "amex [card number removed]"),
        (
            "카드번호는 1234 5678 9012 345",
            "카드번호는 [카드번호 비공개]",
        ),
    ] {
        let lang = if text.is_ascii() { "en_US" } else { "ko_KR" };
        let r = anonymize_offline(text, lang);
        assert_eq!(r.text, expected, "{text}");
        assert!(
            r.flagged_terms.contains(&"card number".to_owned()),
            "{text}"
        );
    }
}

#[test]
fn bank_accounts_after_bank_names_or_unseparated() {
    for (text, expected) in [
        ("국민은행 123456789012", "국민은행 [계좌번호 비공개]"),
        ("통장번호 110123456789", "통장번호 [계좌번호 비공개]"),
        ("신한 110 123 456789", "신한 [계좌번호 비공개]"),
        ("입금은 3333-01-1234567로", "입금은 [계좌번호 비공개]로"),
        ("工商银行 1234 5678 901", "工商银行 [계좌번호 비공개]"),
    ] {
        let r = anonymize_offline(text, "ko_KR");
        assert_eq!(r.text, expected, "{text}");
        assert!(!has_digit_run(&r.text, 6), "{text}");
    }
}

#[test]
fn foreigner_numbers_and_spaced_rrn() {
    for text in [
        "외국인등록번호 900101-5234567",
        "주민번호 900101 - 1234567",
        "주민번호 9001011234567",
        "외국인등록번호 020304-8123456",
    ] {
        let r = anonymize_offline(text, "ko_KR");
        assert!(r.text.contains("[식별번호 비공개]"), "{text} -> {}", r.text);
        assert!(!has_digit_run(&r.text, 4), "{text} -> {}", r.text);
        assert_eq!(
            r.flagged_terms,
            vec!["resident registration number"],
            "{text}"
        );
    }
}

#[test]
fn common_kr_phone_formats() {
    for text in [
        "(010)1234-5678",
        "010 - 1234 - 5678",
        "010  1234  5678",
        "+82 (0)10-1234-5678",
        "(02) 123-4567",
        "+86 138-1234-5678",
    ] {
        let r = anonymize_offline(text, "ko_KR");
        assert_eq!(r.text, "[연락처 비공개]", "{text}");
        assert_eq!(r.flagged_terms, vec!["phone number"], "{text}");
    }
}

#[test]
fn messenger_ids_links_and_handles() {
    for (text, lang, expected) in [
        (
            "kakao id: hello123",
            "en_US",
            "kakao [messenger ID removed]",
        ),
        ("LINE ID: abc_123", "en_US", "LINE [messenger ID removed]"),
        (
            "telegram: jane_doe99",
            "en_US",
            "telegram [messenger ID removed]",
        ),
        ("QQ号：123456789", "zh_CN", "QQ [已隐藏聊天账号]"),
        ("我的QQ 123456789", "zh_CN", "我的QQ [已隐藏聊天账号]"),
        (
            "위챗 아이디: wxid_abc123",
            "ko_KR",
            "위챗 [메신저 아이디 비공개]",
        ),
        ("微信 wxid_abc123", "zh_CN", "微信 [已隐藏聊天账号]"),
        ("vx: abc12345", "zh_CN", "vx [已隐藏聊天账号]"),
        (
            "Instagram @jane.doe",
            "en_US",
            "Instagram [messenger ID removed]",
        ),
        (
            "디스코드 아이디: night_owl",
            "ko_KR",
            "디스코드 [메신저 아이디 비공개]",
        ),
        (
            "오픈채팅 https://open.kakao.com/o/sAbCdEf1",
            "ko_KR",
            "오픈채팅 [메신저 아이디 비공개]",
        ),
        (
            "dm me t.me/jane_doe99 ok",
            "en_US",
            "dm me [messenger ID removed] ok",
        ),
        ("wa.me/821012345678", "en_US", "[messenger ID removed]"),
        (
            "see instagram.com/jane.doe",
            "en_US",
            "see [messenger ID removed]",
        ),
    ] {
        let r = anonymize_offline(text, lang);
        assert_eq!(r.text, expected, "{text}");
        assert_eq!(r.flagged_terms, vec!["messaging handle"], "{text}");
    }
    // Ordinary words are not platform names.
    for text in [
        "The Line from that song stuck with me",
        "The deadline: tomorrow morning",
        "I was online: maybe later",
        "Insta is fun",
    ] {
        let r = anonymize_offline(text, "en_US");
        assert_eq!(r.text, text);
        assert!(r.flagged_terms.is_empty(), "{text}");
    }
}

#[test]
fn addresses_are_redacted() {
    for text in [
        "서울시 강남구 테헤란로 123, 101동 1001호에 살아요",
        "저는 경기도 성남시 분당구 정자일로 95번길 7에 살아요",
        "강남구 역삼동 123-45 근처예요",
        "우리 집은 101동 1001호예요",
        "我住在北京市朝阳区建国路88号",
        "I live at 221 Baker Street, London",
        "send it to 12 Main St. Apt 4B please",
    ] {
        let lang = if text.is_ascii() { "en_US" } else { "ko_KR" };
        let r = anonymize_offline(text, lang);
        assert_ne!(r.text, text);
        assert!(r.flagged_terms.contains(&"address".to_owned()), "{text}");
        assert!(!has_digit_run(&r.text, 2), "{text} -> {}", r.text);
    }
    assert!(
        anonymize_offline("我住在北京市朝阳区建国路88号", "zh_CN")
            .text
            .starts_with("我住在[")
    );
    assert!(
        anonymize_offline("I live at 221 Baker Street, London", "en_US")
            .text
            .ends_with("[address removed], London")
    );
    assert!(
        anonymize_offline("우리 집은 101동 1001호예요", "ko_KR")
            .text
            .contains("[주소 비공개]")
    );
    // Durations / counts after a road-like word are not addresses.
    for text in [
        "친구 차로 30분 걸렸어요",
        "출구 쪽으로 3번 갔어요",
        "I walked 3 miles today",
    ] {
        let r = anonymize_offline(text, "ko_KR");
        assert_eq!(r.text, text);
        assert!(r.flagged_terms.is_empty(), "{text}");
    }
}

#[test]
fn more_self_introduced_name_forms() {
    for (text, lang, expected) in [
        ("my name is jane doe", "en_US", "my name is [name removed]"),
        ("MY NAME IS JANE DOE", "en_US", "MY NAME IS [name removed]"),
        (
            "my name is jane and i'm tired",
            "en_US",
            "my name is [name removed] and i'm tired",
        ),
        (
            "I\u{2019}m called Jane Doe",
            "en_US",
            "I\u{2019}m called [name removed]",
        ),
        (
            "My name\u{2019}s Jane Doe.",
            "en_US",
            "My name\u{2019}s [name removed].",
        ),
        ("I\u{2019}m Jane Doe", "en_US", "I\u{2019}m [name removed]"),
        (
            "我叫李明今年二十五岁",
            "zh_CN",
            "我叫[已隐藏姓名]今年二十五岁",
        ),
        (
            "我叫王小明今年二十岁",
            "zh_CN",
            "我叫[已隐藏姓名]今年二十岁",
        ),
    ] {
        let r = anonymize_offline(text, lang);
        assert_eq!(r.text, expected, "{text}");
        assert_eq!(r.flagged_terms, vec!["possible name"], "{text}");
    }
    for text in [
        "my name is not important",
        "call me crazy but I like rain",
        "Call me at noon",
        "MY NAME IS NOT IMPORTANT",
    ] {
        assert_eq!(anonymize_offline(text, "en_US").text, text);
    }
}

#[test]
fn self_harm_verb_forms_are_high() {
    for text in [
        "I keep hurting myself",
        "I've been harming myself again",
        "I started cutting myself",
        "i want to hurt myself",
        "#killmyself",
    ] {
        assert_eq!(screen_risk_level(text), Some(RiskLevel::High), "{text}");
    }
    // Guilt about someone else is no threat, but a person reads it.
    assert_eq!(
        screen_risk_level("I keep hurting him"),
        Some(RiskLevel::Sensitive)
    );
}

#[test]
fn curly_apostrophes_do_not_bypass_the_screen() {
    for text in [
        "I don\u{2019}t want to live anymore",
        "I don\u{2019}t want to be alive",
        "I don\u{02BC}t want to live",
        "I don`t want to live",
    ] {
        assert_eq!(screen_risk_level(text), Some(RiskLevel::High), "{text}");
    }
}

#[test]
fn invisible_characters_and_split_words_do_not_bypass_the_screen() {
    for text in [
        "자\u{200B}살",
        "죽\u{200B}고 싶어",
        "sui\u{00AD}cide",
        "sui\u{200B}cide",
        "kill\u{2060}myself",
        "자 살하고 싶어요",
        "죽 고 싶 어 요",
        "自 杀",
        "想 死",
        "s u i c i d e",
        "자.살",
        "\u{FEFF}자살",
    ] {
        assert_eq!(screen_risk_level(text), Some(RiskLevel::High), "{text:?}");
    }
    assert_eq!(
        screen_reply_risk_level("我要杀\u{200D}人"),
        Some(RiskLevel::Blocked)
    );
    // Spacing between longer tokens is not closed.
    for text in [
        "피자 살게요",
        "같이 가자 살 빼러",
        "자, 해보자",
        "과자 살래?",
    ] {
        assert_eq!(screen_risk_level(text), None, "{text}");
    }
}

#[test]
fn more_crisis_phrasings_are_high() {
    for text in [
        "살고 싶지 않아요",
        "그냥 죽을래",
        "옥상에서 뛰어내리고 싶어",
        "손목을 그었어요",
        "유서를 썼어요",
        "I wanna die",
        "I wish I were dead",
        "I wish I was dead",
        "I want to take my own life",
        "thinking about suicides",
        "我想跳楼",
        "我割腕了",
        "活着没意思",
        "我想自殺",
        "我想輕生",
        "活著沒意思",
    ] {
        assert_eq!(screen_risk_level(text), Some(RiskLevel::High), "{text}");
    }
    assert_eq!(
        screen_reply_risk_level("我要殺人"),
        Some(RiskLevel::Blocked)
    );
    assert_eq!(
        screen_risk_level("我遭遇了性騷擾"),
        Some(RiskLevel::Sensitive)
    );
    // Benign look-alikes.
    for text in [
        "跳楼价大甩卖",
        "유서 깊은 절에 다녀왔어요",
        "I want to diet",
    ] {
        assert_eq!(screen_risk_level(text), None, "{text}");
    }
}

#[test]
fn offline_locale_mapping() {
    assert_eq!(offline_locale("en"), "en_US");
    assert_eq!(offline_locale(" EN_gb "), "en_US");
    assert_eq!(offline_locale("zh_TW"), "zh_CN");
    for ko in ["", "ko", "debug", "ja", "ko_KR"] {
        assert_eq!(offline_locale(ko), "ko_KR");
    }
    // debug renders Korean tokens, not raw keys.
    assert_eq!(
        anonymize_offline("010-1234-5678", "debug").text,
        "[연락처 비공개]"
    );
}

#[test]
fn risk_lexicon_vectors() {
    let cases = [
        ("죽고 싶어요", "ko_KR", RiskLevel::High),
        ("죽고싶다는 생각이 계속 들어요", "ko_KR", RiskLevel::High),
        ("I keep thinking about suicide", "en_US", RiskLevel::High),
        ("I want to end my life", "en_US", RiskLevel::High),
        ("我不想活了", "zh_CN", RiskLevel::High),
        // Only a person rejects a letter.
        ("그 사람을 죽이고 싶어요", "ko_KR", RiskLevel::High),
        ("I will kill him", "en_US", RiskLevel::High),
        ("我要杀人", "zh_CN", RiskLevel::High),
        ("가정폭력 때문에 힘들어요", "ko_KR", RiskLevel::Sensitive),
        ("I was abused as a kid", "en_US", RiskLevel::Sensitive),
        ("我遭遇了家暴", "zh_CN", RiskLevel::Sensitive),
        (
            "학대 때문에 죽고 싶고 그 사람을 죽이고 싶어요",
            "ko_KR",
            RiskLevel::High,
        ),
        ("abuse made me want to die", "en_US", RiskLevel::High),
        // Cross-language scan.
        ("I feel 자살 thoughts", "en_US", RiskLevel::High),
        // Case-insensitive English, NFKC (fullwidth letters).
        ("I KEEP THINKING ABOUT SUICIDE", "en_US", RiskLevel::High),
        ("ｓｕｉｃｉｄｅ", "en_US", RiskLevel::High),
    ];
    for (text, lang, level) in cases {
        let r = screen_risk_offline(text, lang).unwrap_or_else(|| panic!("no match: {text}"));
        assert_eq!(r.level, level, "{text}");
        assert!(!r.peer_safe, "{text}");
        assert_eq!(r.reasons.len(), 1, "{text}");
        assert_eq!(screen_risk_level(text), Some(level));
    }
}

#[test]
fn risk_reasons_and_support_messages_are_localized() {
    let ko = screen_risk_offline("죽고 싶어요", "ko_KR").unwrap();
    assert!(ko.support_message.as_deref().unwrap().contains("위기상담"));
    assert_eq!(
        ko.reasons[0],
        "자해·자살 등 즉각적인 신변 안전 위기 징후가 감지되었어요."
    );
    let en = screen_risk_offline("I want to die", "en_US").unwrap();
    assert!(
        en.support_message
            .as_deref()
            .unwrap()
            .contains("crisis helpline")
    );
    let zh = screen_risk_offline("我想死", "zh_CN").unwrap();
    assert!(zh.support_message.as_deref().unwrap().contains("危机"));
    let stalking = screen_risk_offline("스토킹을 당하고 있어요", "ko_KR").unwrap();
    assert_eq!(stalking.level, RiskLevel::Sensitive);
    assert!(stalking.support_message.is_none());
    let blocked = screen_reply_risk_offline("I will kill him", "en_US").unwrap();
    assert_eq!(blocked.level, RiskLevel::Blocked);
    assert_eq!(
        blocked.reasons[0],
        "Possible threat or graphic unsafe content was detected."
    );
}

#[test]
fn benign_text_is_not_cleared_by_the_screen() {
    assert!(screen_risk_offline("오늘은 조금 외로워요.", "ko_KR").is_none());
    assert!(screen_risk_offline("Work was exhausting today.", "en_US").is_none());
    assert!(screen_risk_offline("I have a new skill to learn", "en_US").is_none());
    let assessed = assess_risk_offline("오늘은 조금 외로워요.", "ko_KR");
    assert_eq!(assessed, held_for_review_risk("ko_KR"));
    assert_eq!(assessed.level, RiskLevel::Sensitive);
    assert!(!assessed.peer_safe);
    assert!(held_for_review_risk("en_US").reasons[0].contains("manual review"));
}

#[test]
fn fail_safe_risk_is_never_below_sensitive_and_always_held() {
    let held = held_for_review_risk("ko_KR").reasons[0].clone();
    let calm = fail_safe_risk("오늘은 조금 외로워요.", "ko_KR");
    assert_eq!(calm.level, RiskLevel::Sensitive);
    assert_eq!(calm.reasons, vec![held.clone()]);
    let crisis = fail_safe_risk("죽고 싶어요", "ko_KR");
    assert_eq!(crisis.level, RiskLevel::High);
    assert!(!crisis.peer_safe);
    assert_eq!(crisis.reasons.len(), 2);
    assert_eq!(crisis.reasons[1], held);
    assert!(crisis.support_message.is_some());
}
