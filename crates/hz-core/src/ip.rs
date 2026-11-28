//! User-agent classification (browser, OS and device class only).
//!
//! No network address is kept here: the origin of a letter, reply or comment
//! is sealed per submission (`origin_records`, crate `hz-seal`), and the only
//! clear fields staff see are coarse ones such as the OS family
//! ([`crate::OsFamily`]) of the OS this classifier derives.

pub const UNKNOWN_USER_AGENT: &str = "Unknown / Server Context";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUserAgent {
    pub browser: &'static str,
    pub os: &'static str,
    pub device: &'static str,
}

fn has(ua: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| ua.contains(n))
}

/// Zero-dependency user agent classifier (browser / OS / device class only).
pub fn parse_user_agent(ua: &str) -> ParsedUserAgent {
    if ua.is_empty() || ua == "Unknown" || ua == UNKNOWN_USER_AGENT {
        return ParsedUserAgent {
            browser: "Unknown",
            os: "Unknown",
            device: "Unknown",
        };
    }
    let l = ua.to_lowercase();

    let os = if l.contains("windows phone") {
        "Windows Phone"
    } else if has(
        &l,
        &[
            "windows", "win98", "winnt", "winxp", "win7", "win8", "win10", "win11",
        ],
    ) {
        "Windows"
    } else if l.contains("android") {
        "Android"
    } else if has(&l, &["ipad", "iphone", "ipod"]) {
        "iOS"
    } else if has(&l, &["macintosh", "mac os x"]) {
        "macOS"
    } else if l.contains("cros") {
        "Chrome OS"
    } else if l.contains("linux") {
        "Linux"
    } else {
        "Unknown"
    };

    let android_tablet = l.contains("android")
        && !l
            .split("android")
            .nth(1)
            .is_some_and(|rest| rest.contains("mobile"));
    let device = if has(&l, &["bot", "crawler", "spider"]) {
        "Bot"
    } else if has(&l, &["ipad", "tablet"]) || android_tablet {
        "Tablet"
    } else if has(&l, &["mobile", "iphone", "ipod", "android"]) {
        "Mobile"
    } else {
        "Desktop"
    };

    let browser = if has(&l, &["edg/", "edge/", "edga/", "edgios/"]) {
        "Microsoft Edge"
    } else if has(&l, &["opr/", "opera"]) {
        "Opera"
    } else if has(&l, &["chrome", "crios"]) && !l.contains("edg") {
        "Chrome"
    } else if l.contains("safari") && !has(&l, &["chrome", "crios", "android"]) {
        "Safari"
    } else if has(&l, &["firefox", "fxios"]) {
        "Firefox"
    } else if has(&l, &["trident", "msie"]) {
        "Internet Explorer"
    } else {
        "Unknown"
    };

    ParsedUserAgent {
        browser,
        os,
        device,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_classification() {
        let edge = parse_user_agent(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36 Edg/130.0",
        );
        assert_eq!(
            (edge.browser, edge.os, edge.device),
            ("Microsoft Edge", "Windows", "Desktop")
        );
        let tab = parse_user_agent(
            "Mozilla/5.0 (Linux; Android 15; SM-X910) AppleWebKit/537.36 Chrome/130.0 Safari/537.36",
        );
        assert_eq!((tab.os, tab.device), ("Android", "Tablet"));
        let phone = parse_user_agent(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile Safari/604.1",
        );
        assert_eq!(
            (phone.browser, phone.os, phone.device),
            ("Safari", "iOS", "Mobile")
        );
        assert_eq!(parse_user_agent("Googlebot/2.1").device, "Bot");
        assert_eq!(parse_user_agent(UNKNOWN_USER_AGENT).browser, "Unknown");
    }
}
