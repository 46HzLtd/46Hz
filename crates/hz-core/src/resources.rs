//! Built-in crisis hotlines for the offline-capable `EXIT` support suite.
//!
//! Strict geographic boundary: Republic of Korea (KR) and Mainland China (CN)
//! only. Copy is referenced by locale key, never hardcoded.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum CrisisRegion {
    #[serde(rename = "KR")]
    Kr,
    #[serde(rename = "CN")]
    Cn,
}

impl CrisisRegion {
    pub const fn as_str(self) -> &'static str {
        match self {
            CrisisRegion::Kr => "KR",
            CrisisRegion::Cn => "CN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CrisisHotline {
    pub id: &'static str,
    /// Display number, e.g. `1577-0199`.
    pub number: &'static str,
    /// Digits for `tel:` links / native dialers.
    pub tel: &'static str,
    pub region: CrisisRegion,
    pub title_key: &'static str,
    pub subtitle_key: &'static str,
    pub hours_key: &'static str,
    pub description_key: &'static str,
    pub region_label_key: &'static str,
    pub primary: bool,
}

macro_rules! hotline {
    ($id:literal, $number:literal, $tel:literal, $region:ident, $title:literal, $subtitle:literal, $hours:literal, $desc:literal, $primary:literal) => {
        CrisisHotline {
            id: $id,
            number: $number,
            tel: $tel,
            region: CrisisRegion::$region,
            title_key: $title,
            subtitle_key: $subtitle,
            hours_key: $hours,
            description_key: $desc,
            region_label_key: match CrisisRegion::$region {
                CrisisRegion::Kr => "resources.regionKR",
                CrisisRegion::Cn => "resources.regionCN",
            },
            primary: $primary,
        }
    };
}

/// Key names are irregular for historical parity (`hotlineDescCN` for 400, `…CN800` for 010).
pub const CRISIS_HOTLINES: &[CrisisHotline] = &[
    hotline!(
        "kr-109",
        "109",
        "109",
        Kr,
        "resources.hotlineTitle109",
        "resources.hotlineSubtitle109",
        "resources.hotlineHours109",
        "resources.hotlineDesc109",
        true
    ),
    hotline!(
        "kr-1393",
        "1393",
        "1393",
        Kr,
        "resources.hotlineTitle1393",
        "resources.hotlineSubtitle1393",
        "resources.hotlineHours1393",
        "resources.hotlineDesc1393",
        false
    ),
    hotline!(
        "kr-1577-0199",
        "1577-0199",
        "15770199",
        Kr,
        "resources.hotlineTitle1577",
        "resources.hotlineSubtitle1577",
        "resources.hotlineHours1577",
        "resources.hotlineDesc1577",
        false
    ),
    hotline!(
        "kr-1388",
        "1388",
        "1388",
        Kr,
        "resources.hotlineTitle1388",
        "resources.hotlineSubtitle1388",
        "resources.hotlineHours1388",
        "resources.hotlineDesc1388",
        false
    ),
    hotline!(
        "kr-1588-9191",
        "1588-9191",
        "15889191",
        Kr,
        "resources.hotlineTitle9191",
        "resources.hotlineSubtitle9191",
        "resources.hotlineHours9191",
        "resources.hotlineDesc9191",
        false
    ),
    hotline!(
        "kr-1588-5644",
        "1588-5644",
        "15885644",
        Kr,
        "resources.hotlineTitleBbb",
        "resources.hotlineSubtitleBbb",
        "resources.hotlineHoursBbb",
        "resources.hotlineDescBbb",
        false
    ),
    hotline!(
        "cn-400",
        "400-161-9995",
        "4001619995",
        Cn,
        "resources.hotlineTitleCN400",
        "resources.hotlineSubtitleCN400",
        "resources.hotlineHoursCN400",
        "resources.hotlineDescCN",
        true
    ),
    hotline!(
        "cn-12355",
        "12355",
        "12355",
        Cn,
        "resources.hotlineTitleCN12355",
        "resources.hotlineSubtitleCN12355",
        "resources.hotlineHoursCN12355",
        "resources.hotlineDescCN12355",
        false
    ),
    hotline!(
        "cn-010",
        "010-82951332",
        "01082951332",
        Cn,
        "resources.hotlineTitleCN800",
        "resources.hotlineSubtitleCN800",
        "resources.hotlineHoursCN800",
        "resources.hotlineDescCN800",
        false
    ),
];

/// Hotlines shown on the EXIT screen; CN lines only when enabled in settings.
pub fn visible_hotlines(enable_china_support_info: bool) -> Vec<CrisisHotline> {
    CRISIS_HOTLINES
        .iter()
        .copied()
        .filter(|h| enable_china_support_info || h.region == CrisisRegion::Kr)
        .collect()
}

/// v0.2.2 region heuristics for free-form DB `region` values.
pub fn is_cn_region(region: &str) -> bool {
    region.to_uppercase().contains("CN") || region.contains("중국") || region.contains("中国")
}

pub fn is_kr_region(region: &str) -> bool {
    region.to_uppercase().contains("KR") || region.contains("대한민국")
}

/// Only KR/CN support resources may exist (strict geographic crisis boundary).
pub fn is_allowed_region(region: &str) -> bool {
    matches!(region, "KR" | "CN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotlines_are_exactly_the_mandated_numbers() {
        let numbers: Vec<_> = CRISIS_HOTLINES.iter().map(|h| h.number).collect();
        assert_eq!(
            numbers,
            [
                "109",
                "1393",
                "1577-0199",
                "1388",
                "1588-9191",
                "1588-5644",
                "400-161-9995",
                "12355",
                "010-82951332"
            ]
        );
        for h in CRISIS_HOTLINES {
            assert!(h.tel.chars().all(|c| c.is_ascii_digit()), "{}", h.id);
            assert_eq!(h.tel, h.number.replace('-', ""), "{}", h.id);
        }
    }

    #[test]
    fn every_hotline_key_exists_in_all_locales() {
        for h in CRISIS_HOTLINES {
            for key in [
                h.title_key,
                h.subtitle_key,
                h.hours_key,
                h.description_key,
                h.region_label_key,
            ] {
                assert!(crate::i18n::has_key(key), "missing locale key {key}");
            }
        }
    }

    #[test]
    fn china_lines_are_gated() {
        assert!(
            visible_hotlines(false)
                .iter()
                .all(|h| h.region == CrisisRegion::Kr)
        );
        assert_eq!(visible_hotlines(true).len(), CRISIS_HOTLINES.len());
        assert!(is_cn_region("cn") && is_cn_region("中国") && !is_cn_region("KR"));
        assert!(is_kr_region("kr") && is_kr_region("대한민국"));
        assert!(is_allowed_region("KR") && !is_allowed_region("US"));
    }
}
