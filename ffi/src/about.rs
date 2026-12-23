//! What the About window says, as `client::about` words it.

use mailrs_client::about::page;
use mailrs_client::seasonal::look;

use crate::compose::accounts;
use crate::seasonal::HolidayKind;
use crate::{FfiError, PenguinMail};

/// A row that opens a page in the person's browser.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AboutLinkData {
    pub title: String,
    pub subtitle: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AboutData {
    pub version: String,
    pub developer: String,
    pub developer_url: String,
    pub summary: String,
    /// The file to back up, named when an account's mail lives only there.
    pub store: Option<String>,
    pub kept_here: Vec<String>,
    pub links: Vec<AboutLinkData>,
    /// The holiday whose hat the app's mark wears today.
    #[uniffi(default = None)]
    pub season: Option<HolidayKind>,
}

#[uniffi::export]
impl PenguinMail {
    /// The About page for the Mac app. There is no update button: the Mac
    /// app is updated where it came from.
    pub async fn about(&self) -> Result<AboutData, FfiError> {
        self.run(|owned| {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let all = accounts(&owned, &settings).await?;
                let page = page("macOS", &owned.core.store_path, &all);
                let season = settings.seasonal.today(look::today()).map(HolidayKind::from);
                Ok(AboutData {
                    season,
                    version: page.version,
                    developer: page.developer.into(),
                    developer_url: page.developer_url.into(),
                    summary: page.summary,
                    store: page.store,
                    kept_here: page.kept_here,
                    links: page
                        .links
                        .into_iter()
                        .map(|link| AboutLinkData {
                            title: link.title,
                            subtitle: link.subtitle,
                            url: link.url,
                        })
                        .collect(),
                })
            })
        })
        .await?
    }
}
