//! Typing an account's CalDAV and CardDAV servers, for ones discovery did
//! not find. Rust words the sheet, checks each address with its login and
//! keeps the ones that answer; Swift draws the sheet and sends what was
//! typed.

use std::sync::Arc;

use futures::future::LocalBoxFuture;
use mailrs_client::add_account::refused_dav_certificate;
use mailrs_client::preferences::typed_servers::{self, Group, Typed};
use mailrs_sync::certificate::{self, Part};

use crate::setup::{CertificateReview, civil, review_of};
use crate::{FfiError, PenguinMail};

use super::account_of;

/// One server's three fields.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TypedServerGroupData {
    pub url_title: String,
    pub user_title: String,
    pub password_title: String,
    pub url: String,
    /// The user name the person typed before, empty for the account's own.
    pub user: String,
}

impl From<Group> for TypedServerGroupData {
    fn from(group: Group) -> Self {
        TypedServerGroupData {
            url_title: group.url_title,
            user_title: group.user_title,
            password_title: group.password_title,
            url: group.url,
            user: group.user,
        }
    }
}

/// The Calendar and Contacts Servers sheet.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TypedServersData {
    pub title: String,
    pub description: String,
    /// None for a calendar account, whose own server is its sign-in.
    pub calendar: Option<TypedServerGroupData>,
    pub contacts: TypedServerGroupData,
}

/// What the person typed in one group.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TypedServerInput {
    pub url: String,
    pub user: String,
    pub password: String,
}

impl From<TypedServerInput> for Typed {
    fn from(input: TypedServerInput) -> Self {
        Typed {
            url: input.url,
            user: input.user,
            password: input.password,
        }
    }
}

/// How using the typed servers ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TypedServersOutcome {
    /// Every changed server answered and is kept.
    Done,
    /// A server shows a certificate the system refused. Once the person
    /// accepts it through `accept_certificate`, the same call works.
    Certificate { review: CertificateReview },
    /// A server was not taken. The ones before it are kept.
    Said { words: String },
}

#[uniffi::export]
impl PenguinMail {
    /// The sheet for `account`, or none when there is no such account.
    pub async fn typed_servers(&self, account: i64) -> Result<Option<TypedServersData>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Option<TypedServersData>> {
                Box::pin(async move {
                    let found = account_of(&owned, account).await?;
                    let held = owned.core.services_found(account).await.unwrap_or_default();
                    let sheet = typed_servers::sheet(&found, &held);
                    Some(TypedServersData {
                        title: sheet.title,
                        description: sheet.description,
                        calendar: sheet.calendar.map(Into::into),
                        contacts: sheet.contacts.into(),
                    })
                })
            },
        )
        .await
    }

    /// Checks each address that changed, with its login, and keeps the ones
    /// that answer; an address the person emptied stops using that server.
    /// The calendar goes first. The first that does not answer
    /// stops the rest and says why.
    pub async fn use_typed_servers(
        &self,
        account: i64,
        calendar: TypedServerInput,
        contacts: TypedServerInput,
    ) -> Result<TypedServersOutcome, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, TypedServersOutcome> {
                Box::pin(async move {
                    let Some(found) = account_of(&owned, account).await else {
                        return TypedServersOutcome::Said {
                            words: mailrs_domain::translate::gettext("That account is gone."),
                        };
                    };
                    let held = owned.core.services_found(account).await.unwrap_or_default();
                    let wanted =
                        typed_servers::wanted(&found, &held, calendar.into(), contacts.into());
                    for server in wanted {
                        if let Err(err) = typed_servers::keep(&owned.core, &found, server).await {
                            if let Some(issue) = refused_dav_certificate(&err) {
                                certificate::note(account, Part::Typed, Arc::clone(&issue));
                                return TypedServersOutcome::Certificate {
                                    review: review_of(
                                        mailrs_client::certificate::review(&issue, civil),
                                        &issue,
                                    ),
                                };
                            }
                            return TypedServersOutcome::Said {
                                words: typed_servers::problem(&err),
                            };
                        }
                    }
                    TypedServersOutcome::Done
                })
            },
        )
        .await
    }
}
