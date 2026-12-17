//! The person's settings through `PenguinMail`: what Swift reads and
//! changes, with every change going through `Owned::change_settings` so
//! the core carries out what it brings.

use futures::future::LocalBoxFuture;
use mailrs_client::settings::ColorScheme;

use crate::PenguinMail;
use crate::error::FfiError;

/// Light, dark, or the system's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SchemeKind {
    System,
    Light,
    Dark,
}

impl From<ColorScheme> for SchemeKind {
    fn from(scheme: ColorScheme) -> SchemeKind {
        match scheme {
            ColorScheme::System => SchemeKind::System,
            ColorScheme::Light => SchemeKind::Light,
            ColorScheme::Dark => SchemeKind::Dark,
        }
    }
}

/// How the app dresses: what Swift applies to its windows at start and
/// whenever `SettingsChanged` names the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct AppearanceData {
    pub scheme: SchemeKind,
}

#[uniffi::export]
impl PenguinMail {
    /// The style the person chose.
    pub async fn appearance(&self) -> Result<AppearanceData, FfiError> {
        self.run(
            |owned| -> LocalBoxFuture<'static, AppearanceData> {
                Box::pin(async move {
                    AppearanceData {
                        scheme: owned.settings.settings().color_scheme.into(),
                    }
                })
            },
        )
        .await
    }
}

/// A change the tests make before the Settings handle exists to make it.
#[cfg(feature = "fake")]
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TestChange {
    Style(SchemeKind),
    MoveAccount { emails: Vec<String>, email: String, step: i32 },
    WeekStartsOnSunday,
}

#[cfg(feature = "fake")]
#[uniffi::export]
impl PenguinMail {
    /// Makes `change` the way the Settings handle will, for the tests.
    pub async fn change_for_test(&self, change: TestChange) -> Result<(), FfiError> {
        use mailrs_client::settings::Change;
        self.run(
            move |owned| -> LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    owned.change_settings(match change {
                        TestChange::Style(scheme) => Change::ColorScheme(match scheme {
                            SchemeKind::System => ColorScheme::System,
                            SchemeKind::Light => ColorScheme::Light,
                            SchemeKind::Dark => ColorScheme::Dark,
                        }),
                        TestChange::MoveAccount { emails, email, step } => Change::MoveAccount {
                            emails,
                            email,
                            step: step as isize,
                        },
                        TestChange::WeekStartsOnSunday => {
                            Change::WeekStart(mailrs_domain::calendar::week::WeekStart::Sunday)
                        }
                    });
                })
            },
        )
        .await
    }
}
