//! Infallible browser User-Agent resolution, validation, and matching header emulation.

use reqkit::{
    HeaderMap, HeaderName, HeaderValue,
    header::{ACCEPT, ACCEPT_LANGUAGE, REFERER},
};
use ua::{
    Arch, ClientHints, DeviceClass, Engine, FetchMode, GeneratedUa, OsFamily, ParsedUserAgent,
    PlatformInfo, Preset, UaFormat, UaStrictness, parse_user_agent,
};

/// Validates a pre-parsed `User-Agent` to avoid parsing the same string twice.
fn validate_parsed_user_agent(agent: &str, parsed: &ParsedUserAgent) -> bool {
    if parsed.is_bot
        || parsed.browser.engine() == Engine::Unknown
        || parsed.version.is_none()
        || parsed.os == OsFamily::Unknown
        || matches!(parsed.device, DeviceClass::Bot | DeviceClass::Unknown)
    {
        return false;
    }

    if parsed.os == OsFamily::MacOS && !agent.contains("Macintosh; Intel Mac OS X") {
        return false;
    }

    if parsed.browser.is_gecko_family()
        && parsed.os != OsFamily::Ios
        && !agent.contains("; rv:")
    {
        return false;
    }

    if parsed.browser.is_chromium_family()
        && matches!(
            parsed.os,
            OsFamily::Windows | OsFamily::MacOS | OsFamily::Linux | OsFamily::Android
        )
        && !parsed.is_reduced
    {
        return false;
    }

    true
}

/// Returns `true` only if `agent` is a genuine, modern, HTTP-valid browser `User-Agent`.
///
/// Rejects empty strings, invalid HTTP header values, bots/crawlers/CLI clients, unknown
/// browsers/OSes/devices, and legacy `ua` 1.x or unreduced desktop Chromium strings so that
/// persisted state upgrades automatically.
pub(crate) fn is_valid_browser_user_agent(agent: &str) -> bool {
    if agent.is_empty() || HeaderValue::from_str(agent).is_err() {
        return false;
    }
    let parsed = parse_user_agent(agent);
    validate_parsed_user_agent(agent, &parsed)
}

/// Returns an OS-appropriate fallback browser [`Preset`].
fn fallback_browser_preset() -> Preset {
    Preset::for_os(ua::platform::current_os())
        .first()
        .copied()
        .unwrap_or(Preset::ChromeLinux)
}

/// Infallibly generates a realistic modern reduced browser [`GeneratedUa`].
///
/// Uses `ua` 2.0 process-wide detection caching (`cached(true)`) so subsequent client
/// initializations avoid redundant OS browser scans.
pub(crate) fn generate_browser_ua() -> GeneratedUa {
    let generated = ua::builder()
        .strictness(UaStrictness::BestEffort)
        .format(UaFormat::Reduced)
        .prefer_default_browser(true)
        .cached(true)
        .fallback_auto()
        .build()
        .unwrap_or_else(|_| fallback_browser_preset().build());

    if is_valid_browser_user_agent(generated.as_str()) {
        generated
    } else {
        Preset::ChromeLinux.build()
    }
}

/// Precomputed browser identity (`User-Agent`, `Sec-CH-UA*`, and `Sec-Fetch-*` headers).
#[derive(Clone, Debug)]
pub(crate) struct BrowserProfile {
    user_agent: String,
    headers: Vec<(HeaderName, HeaderValue)>,
}

impl BrowserProfile {
    /// Builds a [`BrowserProfile`] from `(name, value)` header pairs.
    fn from_raw(user_agent: String, raw_headers: Vec<(&'static str, String)>) -> Self {
        let mut headers = Vec::with_capacity(raw_headers.len());
        for (name, value) in raw_headers {
            if let (Ok(header_name), Ok(header_value)) =
                (name.parse::<HeaderName>(), HeaderValue::from_str(&value))
            {
                headers.push((header_name, header_value));
            }
        }
        Self {
            user_agent,
            headers,
        }
    }

    /// Builds a [`BrowserProfile`] from a [`GeneratedUa`].
    pub(crate) fn from_generated(generated: GeneratedUa) -> Self {
        let user_agent = generated.as_str().to_owned();
        let raw_headers = generated.headers_with_fetch(FetchMode::SameOrigin);
        Self::from_raw(user_agent, raw_headers)
    }

    /// Builds a [`BrowserProfile`] from a curated [`Preset`].
    pub(crate) fn from_preset(preset: Preset) -> Self {
        Self::from_generated(preset.build())
    }

    /// Reconstructs a [`BrowserProfile`] from a persisted `User-Agent` if valid.
    fn from_persisted(agent: &str) -> Option<Self> {
        if agent.is_empty() || HeaderValue::from_str(agent).is_err() {
            return None;
        }

        let parsed = parse_user_agent(agent);
        if !validate_parsed_user_agent(agent, &parsed) {
            return None;
        }

        let version = parsed.version?;
        let mut platform = PlatformInfo::new(parsed.os, parsed.arch.unwrap_or(Arch::X86_64));
        if let Some(os_ver) = parsed.os_version {
            platform = platform.with_os_version(os_ver);
        }

        let mut raw_headers = Vec::with_capacity(8);
        raw_headers.push(("User-Agent", agent.to_owned()));
        if let Some(hints) = ClientHints::from_browser(&platform, parsed.browser, version) {
            raw_headers.extend(hints.low_entropy_headers());
        }
        for (name, value) in ClientHints::sec_fetch_headers(FetchMode::SameOrigin) {
            raw_headers.push((name, value.to_owned()));
        }

        Some(Self::from_raw(agent.to_owned(), raw_headers))
    }

    /// Resolves a [`BrowserProfile`] from `persisted_agent`, regenerating if invalid.
    ///
    /// The returned boolean is `true` when `persisted_agent` was rejected and a new browser
    /// identity was generated.
    pub(crate) fn resolve(persisted_agent: &str) -> (Self, bool) {
        if let Some(profile) = Self::from_persisted(persisted_agent) {
            (profile, false)
        } else {
            let generated = generate_browser_ua();
            (Self::from_generated(generated), true)
        }
    }

    /// Returns the emulated browser `User-Agent` string.
    pub(crate) fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// Builds the client-wide default [`HeaderMap`] passed once to [`reqkit::HttpClientBuilder`].
    ///
    /// Precomputing all static headers once avoids allocating and populating a fresh header map
    /// on every request.
    pub(crate) fn to_default_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::with_capacity(self.headers.len() + 4);
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        headers.insert(
            ACCEPT_LANGUAGE,
            HeaderValue::from_static("en-GB,en-US;q=0.9,en;q=0.8"),
        );
        headers.insert(REFERER, HeaderValue::from_static("https://nepalstock.com/"));
        self.apply_headers(&mut headers);
        headers
    }

    /// Inserts `User-Agent`, matching `Sec-CH-UA*`, and `Sec-Fetch-*` headers into `headers`.
    pub(crate) fn apply_headers(&self, headers: &mut HeaderMap) {
        for (name, value) in &self.headers {
            headers.insert(name.clone(), value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqkit::header::USER_AGENT;

    #[test]
    fn generate_browser_ua_always_produces_valid_browser_ua() {
        let generated = generate_browser_ua();
        let ua_str = generated.as_str();
        assert!(is_valid_browser_user_agent(ua_str));
        assert!(HeaderValue::from_str(ua_str).is_ok());

        let parsed = parse_user_agent(ua_str);
        assert!(!parsed.is_bot);
        assert_ne!(parsed.browser.engine(), Engine::Unknown);
    }

    #[test]
    fn all_ua_presets_pass_browser_validation() {
        for &preset in Preset::all() {
            let ua_str = preset.user_agent();
            assert!(
                is_valid_browser_user_agent(&ua_str),
                "preset {preset} failed validation: {ua_str}"
            );
            let (profile, regenerated) = BrowserProfile::resolve(&ua_str);
            assert!(!regenerated, "preset {preset} unexpectedly regenerated");
            assert_eq!(profile.user_agent(), ua_str);
        }
    }

    #[test]
    fn validation_rejects_empty_bots_non_browsers_and_legacy_uas() {
        let invalid_cases = [
            "",
            "Mozilla/5.0",
            "nots/0.7.0",
            "curl/8.7.1",
            "reqwest/0.12.0",
            "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)\r\nInjected: bad",
            // Legacy ua 1.0.0 macOS UA missing "Intel"
            "Mozilla/5.0 (Macintosh; Mac OS X 14_2_1) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            // Legacy unreduced Linux Chrome UA
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.86 Safari/537.36",
            // Legacy Firefox UA missing "; rv:"
            "Mozilla/5.0 (X11; Linux x86_64) Gecko/20100101 Firefox/133.0",
        ];

        for bad in invalid_cases {
            assert!(
                !is_valid_browser_user_agent(bad),
                "expected rejection for: {bad:?}"
            );
            let (profile, regenerated) = BrowserProfile::resolve(bad);
            assert!(regenerated, "expected regeneration for: {bad:?}");
            assert!(is_valid_browser_user_agent(profile.user_agent()));
        }
    }

    #[test]
    fn chromium_profile_emits_matching_client_hints_and_sec_fetch_headers() {
        for preset in [Preset::ChromeMacOS, Preset::EdgeWindows] {
            let ua_str = preset.user_agent();
            let (profile, regenerated) = BrowserProfile::resolve(&ua_str);
            assert!(!regenerated);

            let headers = profile.to_default_headers();

            assert_eq!(
                headers.get(USER_AGENT).and_then(|v| v.to_str().ok()),
                Some(ua_str.as_str())
            );
            assert!(headers.contains_key("sec-ch-ua"));
            assert!(headers.contains_key("sec-ch-ua-mobile"));
            assert!(headers.contains_key("sec-ch-ua-platform"));
            assert_eq!(
                headers.get("sec-fetch-dest").and_then(|v| v.to_str().ok()),
                Some("empty")
            );
            assert_eq!(
                headers.get("sec-fetch-mode").and_then(|v| v.to_str().ok()),
                Some("same-origin")
            );
            assert_eq!(
                headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()),
                Some("same-origin")
            );
            assert_eq!(
                headers.get(REFERER).and_then(|v| v.to_str().ok()),
                Some("https://nepalstock.com/")
            );
        }
    }

    #[test]
    fn firefox_and_safari_profiles_omit_client_hints_and_keep_sec_fetch_headers() {
        for preset in [Preset::FirefoxLinux, Preset::SafariMacOS] {
            let ua_str = preset.user_agent();
            let (profile, regenerated) = BrowserProfile::resolve(&ua_str);
            assert!(!regenerated);

            let headers = profile.to_default_headers();

            assert_eq!(
                headers.get(USER_AGENT).and_then(|v| v.to_str().ok()),
                Some(ua_str.as_str())
            );
            assert!(!headers.contains_key("sec-ch-ua"));
            assert!(!headers.contains_key("sec-ch-ua-mobile"));
            assert!(!headers.contains_key("sec-ch-ua-platform"));
            assert_eq!(
                headers.get("sec-fetch-dest").and_then(|v| v.to_str().ok()),
                Some("empty")
            );
            assert_eq!(
                headers.get("sec-fetch-mode").and_then(|v| v.to_str().ok()),
                Some("same-origin")
            );
            assert_eq!(
                headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()),
                Some("same-origin")
            );
        }
    }

    #[test]
    fn apply_headers_overrides_non_browser_user_agent() {
        let profile = BrowserProfile::from_preset(Preset::ChromeLinux);
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static("curl/8.0"));

        profile.apply_headers(&mut headers);
        assert_eq!(
            headers.get(USER_AGENT).and_then(|v| v.to_str().ok()),
            Some(profile.user_agent())
        );
    }
}
