//! Decisions of the WebView2 adapter that read no WebView2 type, kept in
//! plain Rust so every system's tests run them.

/// What a page does when WebView2 says one of its processes failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failed {
    /// The browser process ended. The controller and the environment are
    /// closed, so they are made again before the page draws.
    Rebuild,
    /// The process that drew this page ended; the page draws again.
    Redraw,
    /// A process WebView2 recovers by itself, such as the GPU's.
    Ignore,
}

/// What to do for `COREWEBVIEW2_PROCESS_FAILED_KIND` value `kind`. The
/// adapter asserts the numbers below against the SDK's own constants.
pub(super) fn after(kind: i32) -> Failed {
    match kind {
        BROWSER_PROCESS_EXITED => Failed::Rebuild,
        RENDER_PROCESS_EXITED => Failed::Redraw,
        _ => Failed::Ignore,
    }
}

pub(super) const BROWSER_PROCESS_EXITED: i32 = 0;
pub(super) const RENDER_PROCESS_EXITED: i32 = 1;

/// Most bytes `NavigateToString` is given. Microsoft's limit is 2 MB in
/// total size without saying in which encoding, and a report on the
/// webview project found a page of 1,572,835 characters refused, which is
/// 3 MB as UTF-16. A page over this cap loads from an address instead.
pub(super) const NAVIGATE_TO_STRING_CAP: usize = 1024 * 1024;

/// Whether a page of `bytes` UTF-8 bytes loads from an address.
pub(super) fn served_from_address(bytes: usize) -> bool {
    bytes > NAVIGATE_TO_STRING_CAP
}

/// Whether a page keeps rechecking its place on a timer. Only a page on
/// screen that is cut or hidden by an overlay does: a page whose anchor is
/// unmapped, as under another space or a minimized window, waits for the
/// map and the next paint instead of waking the app ten times a second.
pub(super) fn rechecks(mapped: bool, whole: bool) -> bool {
    mapped && !whole
}

/// Whether the page's own right-click menu keeps the item WebView2 calls
/// `name`: the copying ones only, as on Linux. The names are the English
/// labels in lower camel case, whatever language Windows speaks.
pub(super) fn keeps_menu_item(name: &str) -> bool {
    matches!(name, "copy" | "copyLink" | "copyImage" | "selectAll")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_right_click_only_offers_to_copy() {
        assert!(keeps_menu_item("copy"));
        for name in [
            "saveAs",
            "print",
            "openLinkInNewWindow",
            "inspectElement",
            "",
        ] {
            assert!(!keeps_menu_item(name), "{name}");
        }
    }

    #[test]
    fn only_a_browser_or_render_exit_touches_the_page() {
        assert_eq!(after(BROWSER_PROCESS_EXITED), Failed::Rebuild);
        assert_eq!(after(RENDER_PROCESS_EXITED), Failed::Redraw);
        // Unresponsive, frame render, GPU and utility processes.
        for kind in [2, 3, 6, 10] {
            assert_eq!(after(kind), Failed::Ignore, "{kind}");
        }
    }

    #[test]
    fn an_unmapped_page_does_not_wake_the_app() {
        assert!(!rechecks(false, false));
        assert!(!rechecks(true, true));
        assert!(rechecks(true, false));
    }

    #[test]
    fn a_page_of_one_and_a_half_megabytes_loads_from_an_address() {
        assert!(served_from_address(1_600_000));
        assert!(!served_from_address(NAVIGATE_TO_STRING_CAP));
    }
}
