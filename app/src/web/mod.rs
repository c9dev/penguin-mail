//! The one way to a web engine, for the conversation and for the
//! composer's Preview and forwarded message.
//!
//! [`WebView`] is a handle on one page drawn from HTML the app wrote
//! itself. Two adapters stand behind it, chosen when the app is built:
//! WebKitGTK on Linux, where the page is a GTK widget, and WKWebView on
//! macOS, where WebKitGTK does not exist and the page is a native view laid
//! over an empty GTK widget that holds its place.
//!
//! Each adapter offers the same names: [`WebView`] with its two kinds,
//! `reading` for the conversation and `sealed` for a page that runs no
//! script; [`WeakWebView`]; [`Request`], a picture the page asks for at an
//! address of the app's own scheme; [`Filter`] and [`compile_filter`], the
//! rules that block remote content; [`Finder`], which finds text;
//! [`holds_focus`]; and [`prepare`], which `main` calls before anything
//! else. A caller never names the engine beneath.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "linux")]
mod webkitgtk;
#[cfg(target_os = "linux")]
pub use webkitgtk::*;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(any(target_os = "macos", target_os = "windows", test))]
pub(crate) mod frame;

#[cfg(windows)]
pub(crate) mod owned_text;

#[cfg(any(target_os = "windows", test))]
mod windows_rules;

/// How many widget pixels one CSS pixel takes, measured from the page's
/// own viewport. The page measures in CSS pixels and the widget in its
/// own, and the two meet at the viewport's width: the page says how wide
/// it is in CSS pixels, and the widget knows how wide it is in its own.
/// The engine's zoom level alone is not always the whole story, since a
/// page can draw at a scale the zoom level does not carry, as a high
/// density screen does; `zoom` stands in while the page has said nothing.
pub fn css_to_widget(widget_width: f64, inner_width: f64, zoom: f64) -> f64 {
    if widget_width > 0.0 && inner_width > 0.0 {
        widget_width / inner_width
    } else {
        zoom
    }
}

#[cfg(test)]
mod tests {
    use super::css_to_widget;

    #[test]
    fn the_factor_is_the_widget_width_over_the_pages() {
        // A page that says it is 543 CSS pixels wide inside a 706 pixel
        // widget draws one CSS pixel at 1.3 widget pixels.
        assert!((css_to_widget(706.0, 543.0, 1.0) - 1.3).abs() < 0.001);
        // A page at the widget's own width takes one pixel per pixel,
        // whatever the engine's zoom level claims.
        assert_eq!(css_to_widget(690.0, 690.0, 1.0), 1.0);
    }

    #[test]
    fn the_zoom_level_stands_in_until_the_page_says() {
        assert_eq!(css_to_widget(0.0, 543.0, 1.25), 1.25);
        assert_eq!(css_to_widget(706.0, 0.0, 1.25), 1.25);
    }
}
