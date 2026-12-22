//! The hidden web view that loads a real unsubscribe page, one engine
//! per platform. What a page is, and the run that reads one and decides,
//! are `mailrs_client::unsubscribe_page`.

mod hidden;
#[cfg(target_os = "linux")]
mod webkit;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "macos")]
mod wkwebview;

/// The hidden page that loads a real unsubscribe page.
#[cfg(target_os = "linux")]
pub type PageBrowser = hidden::Hidden<webkit::WebkitEngine>;
/// The hidden page that loads a real unsubscribe page.
#[cfg(target_os = "macos")]
pub type PageBrowser = hidden::Hidden<wkwebview::WkEngine>;
/// The hidden page that loads a real unsubscribe page.
#[cfg(target_os = "windows")]
pub type PageBrowser = hidden::Hidden<windows::WvEngine>;
#[cfg(test)]
pub use hidden::Waits;
