//! Takes tracking parameters off a web link's query, and nothing else.
//!
//! Two tables decide what goes. [`EVERYWHERE`] holds parameters that only
//! ever carry a campaign or an ad click, so they go on any site. The short
//! ones (`si`, `s`, `t`, `ref`, `tag`) mean something else elsewhere, so
//! [`PER_SITE`] names the sites that use them for tracking, by registrable
//! domain. A link to a redirector carries its tracking in the host or the
//! path, where removing a parameter could break it, so it stays as it is.

use url::Url;

/// Names that start a tracking parameter on any site, compared in lower case.
const EVERYWHERE_PREFIXES: &[&str] = &["utm_", "mtm_", "hsa_", "bsft_", "pk_"];

/// Parameters that are tracking on any site, compared in lower case.
const EVERYWHERE: &[&str] = &[
    "fbclid",
    "gclid",
    "gclsrc",
    "gbraid",
    "wbraid",
    "dclid",
    "msclkid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "yclid",
    "igshid",
    "mc_eid",
    "mc_cid",
    "_hsenc",
    "_hsmi",
    "mkt_tok",
    "vero_id",
    "oly_enc_id",
    "oly_anon_id",
    "rb_clickid",
];

/// A site, its parameters, and the prefixes of more of them. A domain
/// ending in `.*` matches the name under any suffix (`amazon.de`).
type Site = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

const PER_SITE: &[Site] = &[
    ("youtube.com", &["si", "feature", "pp"], &[]),
    ("youtu.be", &["si", "feature"], &[]),
    ("spotify.com", &["si", "nd"], &[]),
    ("x.com", &["s", "t", "ref_src", "ref_url"], &[]),
    ("twitter.com", &["s", "t", "ref_src", "ref_url"], &[]),
    (
        "amazon.*",
        &["tag", "ref", "ref_", "linkcode", "linkid", "qid", "sr"],
        &["pd_rd_", "pf_rd_"],
    ),
    (
        "linkedin.com",
        &[
            "trk",
            "trkinfo",
            "trackingid",
            "refid",
            "lipi",
            "midtoken",
            "midsig",
            "trkemail",
            "eid",
            "otptoken",
        ],
        &[],
    ),
    ("reddit.com", &["ref", "ref_source", "share_id"], &[]),
    (
        "facebook.com",
        &[
            "ref", "fref", "mibextid", "__tn__", "__cft__", "notif_id", "notif_t", "hc_ref",
            "refsrc",
        ],
        &[],
    ),
    ("instagram.com", &["igsh"], &[]),
    ("substack.com", &["r", "s", "source"], &[]),
    (
        "ebay.*",
        &[
            "_trkparms",
            "_trksid",
            "mkevt",
            "mkcid",
            "mkrid",
            "campid",
            "customid",
            "toolid",
            "amdata",
        ],
        &[],
    ),
    ("medium.com", &["source", "sk"], &[]),
    (
        "tiktok.com",
        &[
            "_r",
            "_t",
            "is_from_webapp",
            "sender_device",
            "sender_web_id",
            "share_app_id",
            "share_link_id",
            "share_item_id",
            "u_code",
            "tt_from",
            "enter_method",
            "enter_from",
        ],
        &[],
    ),
];

/// First host labels of the services that forward a click and log it.
const REDIRECTOR_HOSTS: &[&str] = &[
    "click", "clicks", "link", "links", "track", "tracking", "trk", "email", "redirect", "url",
    "l", "e", "em",
];

/// First path segments of the same kind of link. A `click` second segment
/// counts too (`/track/click`, `/ls/click`); `/track/` alone does not,
/// since Spotify's tracks live there.
const REDIRECTOR_PATHS: &[&str] = &["click", "redirect", "url"];

/// `href` without its tracking parameters, or `None` when it is no web link
/// or has none to take off.
pub fn strip(href: &str) -> Option<String> {
    let mut url = Url::parse(href).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let domain = psl::domain_str(&host).unwrap_or(&host);
    if redirector(&host, domain, &url) {
        return None;
    }
    let site = PER_SITE
        .iter()
        .find(|(name, ..)| on_site(name, domain, &host));
    let query = url.query()?;
    let mut kept = Vec::new();
    for part in query.split('&') {
        let key = url::form_urlencoded::parse(part.as_bytes())
            .next()
            .map(|(key, _)| key.to_ascii_lowercase())
            .unwrap_or_default();
        if !tracking(&key, site) {
            kept.push(part);
        }
    }
    if kept.len() == query.split('&').count() {
        return None;
    }
    url.set_query((!kept.is_empty()).then(|| kept.join("&")).as_deref());
    Some(url.into())
}

fn tracking(key: &str, site: Option<&Site>) -> bool {
    EVERYWHERE.contains(&key)
        || EVERYWHERE_PREFIXES
            .iter()
            .any(|prefix| key.starts_with(prefix))
        || site.is_some_and(|(_, names, prefixes)| {
            names.contains(&key) || prefixes.iter().any(|prefix| key.starts_with(prefix))
        })
}

fn on_site(entry: &str, domain: &str, host: &str) -> bool {
    match entry.strip_suffix(".*") {
        Some(name) => {
            let suffix = psl::suffix_str(host).unwrap_or_default();
            domain
                .strip_suffix(suffix)
                .and_then(|rest| rest.strip_suffix('.'))
                == Some(name)
        }
        None => entry == domain,
    }
}

fn redirector(host: &str, domain: &str, url: &Url) -> bool {
    let first_label = host.split('.').next().unwrap_or_default();
    let mut segments = url
        .path_segments()
        .into_iter()
        .flatten()
        .map(str::to_ascii_lowercase);
    let (first, second) = (segments.next(), segments.next());
    (host != domain && REDIRECTOR_HOSTS.contains(&first_label))
        || first.is_some_and(|first| REDIRECTOR_PATHS.contains(&first.as_str()))
        || second.is_some_and(|second| second == "click")
}

#[cfg(test)]
mod tests {
    use super::strip;

    #[test]
    fn campaign_and_ad_parameters_go_on_any_site() {
        assert_eq!(
            strip("https://shop.example/a?id=7&utm_source=news&fbclid=x&utm_medium=mail"),
            Some("https://shop.example/a?id=7".into())
        );
        assert_eq!(
            strip("https://shop.example/a?MC_EID=1&mc_cid=2&x=y"),
            Some("https://shop.example/a?x=y".into())
        );
    }

    #[test]
    fn a_link_with_no_trackers_is_left_alone() {
        assert_eq!(strip("https://shop.example/a?id=7&page=2"), None);
        assert_eq!(strip("https://shop.example/a"), None);
        assert_eq!(strip("mailto:me@example.com?utm_source=x"), None);
    }

    #[test]
    fn a_short_parameter_goes_only_on_a_site_that_tracks_with_it() {
        assert_eq!(
            strip("https://youtu.be/abc?si=zzz&t=30"),
            Some("https://youtu.be/abc?t=30".into())
        );
        assert_eq!(
            strip("https://example.org/page?si=1&s=2&t=3&ref=4&tag=5"),
            None
        );
        assert_eq!(strip("https://youtube.example/watch?si=1"), None);
    }

    #[test]
    fn a_site_matches_by_registrable_domain() {
        assert_eq!(
            strip("https://open.spotify.com/track/1?si=abc"),
            Some("https://open.spotify.com/track/1".into())
        );
        assert_eq!(
            strip("https://www.amazon.co.uk/dp/B0?tag=aff-21&th=1"),
            Some("https://www.amazon.co.uk/dp/B0?th=1".into())
        );
        assert_eq!(strip("https://amazon.example.org/dp/B0?tag=1"), None);
    }

    #[test]
    fn a_redirector_link_is_unchanged() {
        assert_eq!(strip("https://click.news.example/x?utm_source=a&u=1"), None);
        assert_eq!(strip("https://news.example/track/click?utm_source=a"), None);
    }

    #[test]
    fn fragment_and_order_stay_and_an_empty_query_goes() {
        assert_eq!(
            strip("https://shop.example/a?b=1&utm_source=x&a=2#top"),
            Some("https://shop.example/a?b=1&a=2#top".into())
        );
        assert_eq!(
            strip("https://shop.example/a?utm_source=x&gclid=y#top"),
            Some("https://shop.example/a#top".into())
        );
    }
}
