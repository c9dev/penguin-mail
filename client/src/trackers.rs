//! Takes tracking parameters off a web link's query, and nothing else.
//!
//! Two sets of rules decide what goes. [`is_global_param`] holds parameters
//! that only carry a campaign, ad click, or newsletter recipient id, so they
//! go on any site. Short or ambiguous names (`si`, `s`, `t`, `ref`, `tag`)
//! mean something else elsewhere, so [`SiteRule`] matches them only on the
//! hosts that use them for tracking, and limits Amazon, Twitter/X, and eBay
//! rules to storefront subdomains so developer and documentation sites such as
//! `docs.aws.amazon.com`, `developer.x.com`, and `developer.ebay.com` stay
//! untouched.
//!
//! Kept because stripping on click breaks links:
//! - `mkt_tok`: required by Marketo unsubscribe and preference links.
//! - `notification_referrer_id`: marks GitHub notifications read on click.
//! - `sk` on Medium: Friend Link key that grants access to member stories.
//! - `midToken`, `midSig`, `otpToken` on LinkedIn: signed auth and unsubscribe tokens.
//! - non-Matomo `pk_*`: avoids Stripe publishable keys (`pk_live_*`) and primary keys.
//! - `ad_id`, `adset_id`, `campaign_id`, `adgroupid`: collide with resource ids on
//!   classifieds (e.g. OLX), fundraising pages, and ad dashboards; omitted from global
//!   lists in AdGuard, uBlock Origin, ClearURLs, and Brave.
//!
//! A link to a click-tracking redirector carries its tracking in the host or
//! path (and may sign its query string), so it stays as it is.

use std::borrow::Cow;

use url::{Position, Url};

use crate::link_safety::site_of;

/// `href` without its tracking parameters, or `None` when it is no web link
/// or has none to take off.
pub fn strip(href: &str) -> Option<String> {
    if !href.as_bytes().contains(&b'?') {
        return None;
    }
    let url = Url::parse(href.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let query = url.query()?;
    let domain = site_of(&url)?;
    strip_with_domain(&url, query, domain)
}

/// For a parsed `http` or `https` link, returns its registrable destination
/// site (or literal IP host) and, when it carries tracking parameters, the
/// cleaned link. Resolves the site once for callers that need both.
pub fn web_link(url: &Url) -> Option<(&str, Option<String>)> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let domain = site_of(url)?;
    let clean = url
        .query()
        .and_then(|query| strip_with_domain(url, query, domain));
    Some((domain, clean))
}

fn strip_with_domain(url: &Url, query: &str, domain: &str) -> Option<String> {
    let host = url.host_str()?.trim_end_matches('.');
    if redirector(host, domain, url) {
        return None;
    }
    let site_rule = SiteRule::for_host(host, domain);
    strip_query(url, query, site_rule)
}

fn strip_query(url: &Url, query: &str, site_rule: Option<SiteRule>) -> Option<String> {
    let mut out: Option<String> = None;
    let mut has_param = false;
    let mut offset = 0usize;

    let mut append = |buf: &mut String, pair: &str| {
        buf.push(if has_param { '&' } else { '?' });
        buf.push_str(pair);
        has_param = true;
    };

    for part in query.split('&') {
        let pair_start = offset;
        offset += part.len() + 1;
        if part.is_empty() {
            continue;
        }
        let raw_key = part.split_once('=').map_or(part, |(k, _)| k);
        if !raw_key.is_empty() && is_tracker(raw_key, site_rule) {
            if out.is_none() {
                let mut buf = String::with_capacity(url.as_str().len());
                buf.push_str(&url[..Position::AfterPath]);
                for kept in query[..pair_start].split('&').filter(|p| !p.is_empty()) {
                    append(&mut buf, kept);
                }
                out = Some(buf);
            }
        } else if let Some(buf) = out.as_mut() {
            append(buf, part);
        }
    }

    out.map(|mut buf| {
        buf.push_str(&url[Position::AfterQuery..]);
        buf
    })
}

fn is_tracker(raw_key: &str, site_rule: Option<SiteRule>) -> bool {
    let key = decode_key(raw_key);
    is_global_param(&key) || site_rule.is_some_and(|rule| rule.is_tracker(&key))
}

/// Decodes a query key to lowercase, avoiding allocation on the common
/// ASCII-lowercase path with no percent-escapes or `+` signs.
fn decode_key(raw: &str) -> Cow<'_, str> {
    if !raw
        .bytes()
        .any(|b| b.is_ascii_uppercase() || b == b'%' || b == b'+')
    {
        return Cow::Borrowed(raw);
    }
    let decoded = url::form_urlencoded::parse(raw.as_bytes())
        .next()
        .map(|(k, _)| {
            let mut s = k.into_owned();
            s.make_ascii_lowercase();
            s
        })
        .unwrap_or_default();
    Cow::Owned(decoded)
}

/// Dispatches an exact string match by its first byte while keeping the caller
/// list grouped by provider. The `const` assertion ensures every literal's
/// first byte has an arm, and inline `const` blocks fold non-matching checks
/// away before codegen.
macro_rules! match_by_first_byte {
    ($key:expr, [$($b:literal),+ $(,)?], $($s:literal)|+ $(|)?) => {'matched: {
        const _: () = {
            const fn covered(byte: u8) -> bool {
                matches!(byte, $($b)|+)
            }
            $(assert!(
                !$s.is_empty() && covered($s.as_bytes()[0]),
                "add the parameter's first byte to match_by_first_byte!",
            );)+
        };
        let Some(&first) = $key.as_bytes().first() else {
            break 'matched false;
        };
        macro_rules! arm {
            ($byte:literal) => {{
                $(
                    if const { $s.as_bytes()[0] == $byte } && $key == $s {
                        break 'matched true;
                    }
                )+
                false
            }};
        }
        match first {
            $($b => arm!($b),)+
            _ => false,
        }
    }};
}

/// Parameters and prefixes that only carry campaign, ad-click, or newsletter
/// tracking on any host. Kept out of line and dispatched by first byte so
/// common misses do not scan a large single-length bucket.
#[inline(never)]
fn is_global_param(key: &str) -> bool {
    if key.starts_with("utm_")
        || key.starts_with("mtm_")
        || key.starts_with("hsa_")
        || key.starts_with("bsft_")
    {
        return true;
    }
    match_by_first_byte!(
        key,
        [
            b'_', b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h', b'i', b'j', b'k', b'l', b'm',
            b'n', b'o', b'p', b'q', b'r', b's', b't', b'u', b'v', b'w', b'x', b'y', b'z',
        ],
        // Google ads and analytics.
        "gclid"
            | "gclsrc"
            | "gbraid"
            | "wbraid"
            | "dclid"
            | "gad_source"
            | "gad_campaignid"
            | "srsltid"
            | "_ga"
            | "_gl"
            | "_gac"
            | "_gcl_au"
            | "_gcl_aw"
            | "_gcl_dc"
            // Meta (Facebook / Instagram).
            | "fbclid"
            | "fb_action_ids"
            | "fb_action_types"
            | "fb_source"
            | "fb_ref"
            | "igshid"
            | "igsh"
            | "ig_rid"
            // Microsoft, LinkedIn, X, TikTok, Reddit, Pinterest, Snapchat.
            | "msclkid"
            | "li_fat_id"
            | "twclid"
            | "__twitter_impression"
            | "ttclid"
            | "rdt_cid"
            | "epik"
            | "sccid"
            // Yahoo and Yandex.
            | "guccounter"
            | "guce_referrer"
            | "guce_referrer_sig"
            | "yclid"
            | "ymclid"
            | "ysclid"
            | "_openstat"
            // Email marketing and newsletter platforms.
            | "mc_cid"
            | "mc_eid"
            | "_hsenc"
            | "_hsmi"
            | "__hsfp"
            | "__hssc"
            | "__hstc"
            | "hsctatracking"
            | "_ke"
            | "_kx"
            | "vgo_ee"
            | "_bhlid"
            | "ck_subscriber_id"
            | "ml_subscriber"
            | "ml_subscriber_hash"
            | "oly_anon_id"
            | "oly_enc_id"
            | "vero_id"
            | "vero_conv"
            | "__s"
            | "_bta_tid"
            | "_bta_c"
            | "trk_contact"
            | "trk_msg"
            | "trk_module"
            | "trk_sid"
            | "dm_i"
            | "sfmc_id"
            | "sfmc_activityid"
            | "sfmc_sub"
            | "spjobid"
            | "spmailingid"
            | "spreportid"
            | "spuserid"
            | "elqaid"
            | "elqak"
            | "elqat"
            | "elqcampaignid"
            | "elqtrack"
            | "elqtrackid"
            | "sc_cid"
            | "sc_lid"
            | "sc_uid"
            | "sc_llid"
            | "sc_eh"
            | "ss_source"
            | "ss_campaign_id"
            | "ss_email_id"
            | "ss_campaign_name"
            | "ss_campaign_sent_date"
            | "mi_u"
            | "mi_ecmp"
            | "nr_email_referer"
            | "oft_id"
            | "oft_k"
            | "oft_lk"
            | "oft_d"
            | "oft_c"
            | "oft_ck"
            | "oft_ids"
            | "oft_sk"
            // Substack (also appears on custom-domain newsletters).
            | "triedredirect"
            | "isfreemail"
            // Matomo / Piwik and internal campaign parameters.
            // Specific Matomo names avoid stripping unrelated `pk_*` keys such
            // as Stripe publishable keys (`pk_live_*`) or primary-key ids.
            | "pk_campaign"
            | "pk_cid"
            | "pk_content"
            | "pk_keyword"
            | "pk_kwd"
            | "pk_medium"
            | "pk_source"
            | "pk_vid"
            | "itm_campaign"
            | "itm_content"
            | "itm_medium"
            | "itm_source"
            | "itm_term"
            // Analytics, attribution, and affiliate networks.
            | "s_cid"
            | "s_kwcid"
            | "ef_id"
            | "_branch_match_id"
            | "_branch_referrer"
            | "irclickid"
            | "irgwc"
            | "cjevent"
            | "cjdata"
            | "ranmid"
            | "raneaid"
            | "ransiteid"
            | "zanpid"
            | "awc"
            | "oborigurl"
            | "ob_click_id"
            | "tblci"
            | "rb_clickid"
            | "wickedid"
            | "hmb_campaign"
            | "hmb_medium"
            | "hmb_source"
            | "wt_mc"
            | "wt_zmc"
            | "wt.mc_id"
            | "wt.mc_ev"
            | "wt.srch"
            | "xtor"
            | "ncid"
            | "at_medium"
            | "at_campaign"
            | "at_custom1"
            | "at_custom2"
            | "at_custom3"
            | "at_custom4"
            | "at_creation"
            | "at_variant"
            | "at_format"
            | "at_general_placement"
            | "at_detail_placement"
            | "at_ptr_name"
            | "at_emailtype"
            | "at_recipient_id"
            | "at_recipient_list"
            | "at_link_id"
            | "at_link_type"
            | "at_link_origin"
            | "at_bbc_team"
            | "at_campaign_type"
            | "ns_mchannel"
            | "ns_source"
            | "ns_campaign"
            | "ns_linkname"
            | "ns_fee"
    )
}

#[derive(Clone, Copy)]
enum SiteRule {
    YouTube,
    Spotify,
    Twitter,
    Amazon,
    LinkedIn,
    Reddit,
    Facebook,
    Substack,
    Ebay,
    Medium,
    TikTok,
}

impl SiteRule {
    #[inline(never)]
    fn for_host(host: &str, domain: &str) -> Option<Self> {
        match domain {
            "youtube.com" | "youtu.be" | "youtube-nocookie.com" => Some(Self::YouTube),
            "spotify.com" => Some(Self::Spotify),
            "twitter.com" | "x.com" => {
                host_is_one_of(host, domain, &["www", "mobile", "m"]).then_some(Self::Twitter)
            }
            "linkedin.com" => Some(Self::LinkedIn),
            "reddit.com" => Some(Self::Reddit),
            "facebook.com" | "fb.com" | "fb.watch" => Some(Self::Facebook),
            "substack.com" => Some(Self::Substack),
            "medium.com" => Some(Self::Medium),
            "tiktok.com" => Some(Self::TikTok),
            _ if domain
                .strip_prefix("amazon.")
                .is_some_and(is_amazon_storefront_tld) =>
            {
                host_is_one_of(host, domain, &["www", "smile", "m"]).then_some(Self::Amazon)
            }
            _ if domain
                .strip_prefix("ebay.")
                .is_some_and(is_ebay_storefront_tld) =>
            {
                host_is_one_of(host, domain, &["www", "m"]).then_some(Self::Ebay)
            }
            _ => None,
        }
    }
    #[inline(never)]
    fn is_tracker(self, key: &str) -> bool {
        match self {
            Self::YouTube => matches!(
                key,
                "si" | "pp" | "feature" | "embeds_referring_origin" | "source_ve_path"
            ),
            Self::Spotify => matches!(key, "si" | "nd" | "sp_cid" | "dlsi" | "pi" | "referral"),
            Self::Twitter => matches!(key, "s" | "t" | "ref_src" | "ref_url" | "refsrc"),
            Self::Amazon => {
                key.starts_with("pf_rd_")
                    || key.starts_with("pd_rd_")
                    || matches!(
                        key,
                        "tag"
                            | "ref"
                            | "ref_"
                            | "refrid"
                            | "qid"
                            | "sr"
                            | "sprefix"
                            | "spia"
                            | "crid"
                            | "dib"
                            | "dib_tag"
                            | "linkcode"
                            | "linkid"
                            | "camp"
                            | "creative"
                            | "creativeasin"
                            | "ascsubtag"
                            | "content-id"
                    )
            }
            Self::LinkedIn => matches!(
                key,
                "trk"
                    | "trkemail"
                    | "trkinfo"
                    | "trackingid"
                    | "refid"
                    | "lipi"
                    | "licu"
                    | "eid"
                    | "originalsubdomain"
                    | "original_referer"
                    | "originalreferer"
                    | "rcm"
            ),
            Self::Reddit => matches!(
                key,
                "ref"
                    | "ref_source"
                    | "ref_campaign"
                    | "share_id"
                    | "rdt"
                    | "correlation_id"
                    | "$deep_link"
                    | "$3p"
                    | "$original_url"
            ),
            Self::Facebook => {
                key.starts_with("__cft__")
                    || key.starts_with("__xts__")
                    || matches!(
                        key,
                        "__tn__"
                            | "ref"
                            | "fref"
                            | "mibextid"
                            | "notif_id"
                            | "notif_t"
                            | "hc_ref"
                            | "refsrc"
                    )
            }
            Self::Substack => matches!(key, "r" | "s" | "source"),
            Self::Ebay => matches!(
                key,
                "_trkparms"
                    | "_trksid"
                    | "mkevt"
                    | "mkcid"
                    | "mkrid"
                    | "campid"
                    | "customid"
                    | "toolid"
                    | "amdata"
            ),
            Self::Medium => key == "source",
            Self::TikTok => matches!(
                key,
                "_r" | "_t"
                    | "_d"
                    | "is_from_webapp"
                    | "sender_device"
                    | "sender_web_id"
                    | "share_app_id"
                    | "share_app_name"
                    | "share_iid"
                    | "share_link_id"
                    | "share_item_id"
                    | "share_region"
                    | "social_share_type"
                    | "sec_user_id"
                    | "sec_uid"
                    | "user_id"
                    | "u_code"
                    | "ug_btm"
                    | "tt_from"
                    | "enter_method"
                    | "enter_from"
                    | "embed_source"
                    | "referer_url"
                    | "referer_video_id"
                    | "refer"
                    | "trackparams"
            ),
        }
    }
}

/// Whether `host` is the apex `domain` or `<sub.><domain>` for one of `subs`.
/// `Url::parse` normalizes domain hosts to lowercase ASCII.
fn host_is_one_of(host: &str, domain: &str, subs: &[&str]) -> bool {
    if host == domain {
        return true;
    }
    let Some(prefix) = host.strip_suffix(domain).and_then(|p| p.strip_suffix('.')) else {
        return false;
    };
    subs.contains(&prefix)
}

fn is_amazon_storefront_tld(tld: &str) -> bool {
    matches!(
        tld,
        "com"
            | "ca"
            | "cn"
            | "co.uk"
            | "de"
            | "fr"
            | "es"
            | "it"
            | "nl"
            | "pl"
            | "se"
            | "co.jp"
            | "com.au"
            | "com.br"
            | "com.mx"
            | "com.be"
            | "com.tr"
            | "in"
            | "sg"
            | "ae"
            | "sa"
            | "eg"
            | "ie"
            | "co.za"
    )
}

fn is_ebay_storefront_tld(tld: &str) -> bool {
    matches!(
        tld,
        "com"
            | "co.uk"
            | "de"
            | "fr"
            | "es"
            | "it"
            | "ca"
            | "com.au"
            | "nl"
            | "pl"
            | "at"
            | "ch"
            | "be"
            | "ie"
            | "com.hk"
            | "com.sg"
            | "com.my"
            | "ph"
    )
}

/// Whether `url` looks like a click-tracking redirector whose query string
/// may be signed (leaving it alone prevents breaking links on left click).
/// `/track/` alone does not count, since Spotify's tracks live there.
#[inline(never)]
fn redirector(host: &str, domain: &str, url: &Url) -> bool {
    if host != domain {
        let first_label = host.split('.').next().unwrap_or_default();
        if matches!(
            first_label,
            "click"
                | "clicks"
                | "link"
                | "links"
                | "track"
                | "tracking"
                | "trk"
                | "email"
                | "redirect"
                | "url"
                | "l"
                | "e"
                | "em"
        ) {
            return true;
        }
    }
    let path = url.path();
    let mut segments = path.strip_prefix('/').unwrap_or(path).split('/');
    let first = segments.next().unwrap_or_default();
    if first.eq_ignore_ascii_case("click")
        || first.eq_ignore_ascii_case("redirect")
        || first.eq_ignore_ascii_case("url")
    {
        return true;
    }
    let second = segments.next();
    if domain == "eloqua.com"
        && first.eq_ignore_ascii_case("e")
        && second.is_some_and(|s| s.eq_ignore_ascii_case("er"))
    {
        return true;
    }
    second.is_some_and(|second| second.eq_ignore_ascii_case("click"))
}

#[cfg(test)]
mod tests {
    use super::{Url, strip, web_link};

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
        assert_eq!(
            strip("https://news.example/post?id=1&_ke=abc&vgo_ee=def&_bhlid=ghi&xtor=EPR-1"),
            Some("https://news.example/post?id=1".into())
        );
    }

    #[test]
    fn a_link_with_no_trackers_is_left_alone() {
        assert_eq!(strip("https://shop.example/a?id=7&page=2"), None);
        assert_eq!(strip("https://shop.example/a"), None);
        assert_eq!(strip("mailto:me@example.com?utm_source=x"), None);
    }

    #[test]
    fn marketo_unsubscribe_token_and_non_matomo_pk_params_stay() {
        assert_eq!(
            strip("https://info.vendor.example/unsubscribe?mkt_tok=abc123"),
            None
        );
        assert_eq!(
            strip("https://app.example/checkout?pk_live_key=1&pk_id=42"),
            None
        );
        assert_eq!(
            strip("https://donate.example.org/give?campaign_id=42&amount=10"),
            None
        );
        assert_eq!(
            strip("https://ads.example.org/view?ad_id=1&adset_id=2&adgroupid=3"),
            None
        );
        assert_eq!(
            strip("https://medium.com/@author/story-123?source=friends_link&sk=secret"),
            Some("https://medium.com/@author/story-123?sk=secret".into())
        );
        assert_eq!(
            strip(
                "https://www.linkedin.com/comm/psettings/email-unsubscribe?midToken=a&midSig=b&otpToken=c&trk=email"
            ),
            Some(
                "https://www.linkedin.com/comm/psettings/email-unsubscribe?midToken=a&midSig=b&otpToken=c".into()
            )
        );
        assert_eq!(
            strip("https://app.example/page?id=1&pk_campaign=spring&pk_kwd=mail"),
            Some("https://app.example/page?id=1".into())
        );
    }

    #[test]
    fn a_short_parameter_goes_only_on_a_site_that_tracks_with_it() {
        assert_eq!(
            strip("https://youtu.be/abc?si=zzz&t=30"),
            Some("https://youtu.be/abc?t=30".into())
        );
        assert_eq!(
            strip(
                "https://www.youtube-nocookie.com/embed/abc?si=zzz&embeds_referring_origin=https://mail.example"
            ),
            Some("https://www.youtube-nocookie.com/embed/abc".into())
        );
        assert_eq!(
            strip("https://example.org/page?si=1&s=2&t=3&ref=4&tag=5"),
            None
        );
        assert_eq!(strip("https://youtube.example/watch?si=1"), None);
    }

    #[test]
    fn developer_subdomains_are_not_treated_as_storefronts() {
        assert_eq!(
            strip("https://docs.aws.amazon.com/s3/index.html?ref=1&tag=2"),
            None
        );
        assert_eq!(strip("https://developer.x.com/en/docs?s=1&t=2"), None);
        assert_eq!(
            strip("https://developer.ebay.com/api-docs?mkevt=1&_trksid=2"),
            None
        );
        assert_eq!(
            strip("https://open.spotify.com/track/1?si=abc&sp_cid=xyz"),
            Some("https://open.spotify.com/track/1".into())
        );
        assert_eq!(
            strip("https://www.amazon.co.uk/dp/B0?tag=aff-21&th=1&pd_rd_w=foo"),
            Some("https://www.amazon.co.uk/dp/B0?th=1".into())
        );
        assert_eq!(
            strip("https://m.x.com/user/status/1?s=20&t=abc"),
            Some("https://m.x.com/user/status/1".into())
        );
        assert_eq!(
            strip("https://www.ebay.co.uk/itm/123?_trksid=p1&_trkparms=p2&var=3"),
            Some("https://www.ebay.co.uk/itm/123?var=3".into())
        );
        assert_eq!(strip("https://amazon.example.org/dp/B0?tag=1"), None);
    }

    #[test]
    fn facebook_indexed_and_short_domain_trackers_go() {
        assert_eq!(
            strip(
                "https://www.facebook.com/post/1?id=9&__cft__%5B0%5D=AZX&__xts__%5B68%5D=foo&__tn__=R"
            ),
            Some("https://www.facebook.com/post/1?id=9".into())
        );
        assert_eq!(
            strip("https://fb.watch/abc123/?mibextid=xyz"),
            Some("https://fb.watch/abc123/".into())
        );
    }

    #[test]
    fn a_redirector_link_is_unchanged() {
        assert_eq!(strip("https://click.news.example/x?utm_source=a&u=1"), None);
        assert_eq!(strip("https://news.example/track/click?utm_source=a"), None);
        assert_eq!(
            strip("https://s1234.t.eloqua.com/e/er?s=1&lid=2&elqTrackId=abc"),
            None
        );
    }

    #[test]
    fn uppercase_hosts_and_control_bytes_still_work() {
        assert_eq!(
            strip("HTTPS://WWW.AMAZON.CO.UK/dp/B0?TAG=aff-21&th=1"),
            Some("https://www.amazon.co.uk/dp/B0?th=1".into())
        );
        assert_eq!(strip("HTTPS://CLICK.NEWS.EXAMPLE/x?utm_source=a&u=1"), None);
        assert_eq!(
            strip("https://shop.example/a?u\ttm_source=mail&id=1"),
            Some("https://shop.example/a?id=1".into())
        );
        assert_eq!(
            strip("https://shop.example/a?utm_source\x01"),
            Some("https://shop.example/a".into())
        );
        assert_eq!(
            strip("https://shop.example/a#section?utm_source=mail"),
            None
        );
        let parsed = Url::parse("https://www.amazon.co.uk/dp/B0?tag=aff-21&th=1").unwrap();
        assert_eq!(
            web_link(&parsed),
            Some((
                "amazon.co.uk",
                Some("https://www.amazon.co.uk/dp/B0?th=1".into())
            ))
        );
    }

    #[test]
    fn fragment_order_and_percent_encoding_stay_and_empty_query_goes() {
        assert_eq!(
            strip("https://shop.example/a?b=1&utm_source=x&a=2#top"),
            Some("https://shop.example/a?b=1&a=2#top".into())
        );
        assert_eq!(
            strip("https://shop.example/a?utm_source=x&gclid=y#top"),
            Some("https://shop.example/a#top".into())
        );
        assert_eq!(
            strip("https://shop.example/a?q=hello%20world&%75tm_source=mail"),
            Some("https://shop.example/a?q=hello%20world".into())
        );
        assert_eq!(
            strip("http://192.168.0.1/status?utm_source=mail&id=1"),
            Some("http://192.168.0.1/status?id=1".into())
        );
    }
}
