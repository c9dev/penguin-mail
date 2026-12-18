//! An account's own menu for Swift: its name and color, and removing it.
//! The words are `mailrs_client::offered` and `format`; the settings
//! changes go the way the Settings window's do.

use futures::future::LocalBoxFuture;
use mailrs_client::format::{PALETTE, palette_name};
use mailrs_client::settings::Change;
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{Provider, RemoveSetting};

use crate::{FfiError, PenguinMail};

/// A color the account can have.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ColorChoice {
    pub index: u32,
    pub name: String,
    /// `#rrggbb`.
    pub hex: String,
}

/// What the account's Name and Color items show.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountLook {
    pub rename_title: String,
    pub rename_body: String,
    /// The name the sidebar shows now, empty for the address.
    pub name: String,
    pub placeholder: String,
    pub colors: Vec<ColorChoice>,
    pub selected_color: Option<u32>,
}

/// The question before an account goes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoveQuestion {
    pub title: String,
    pub body: String,
    pub confirm: String,
}

/// How a removal ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RemoveAnswer {
    Removed {
        line: String,
    },
    /// Messages the server holds could not all be called back: ask again.
    StillHeld {
        question: RemoveQuestion,
    },
    Failed {
        line: String,
    },
    Nothing,
}

#[uniffi::export]
impl PenguinMail {
    /// What the account's Name and Color items offer, or nothing when it
    /// is gone.
    pub async fn account_look(&self, account: i64) -> Result<Option<AccountLook>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Option<AccountLook>> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, account))
                        .await
                        .ok()
                        .flatten()?;
                    let settings = owned.settings.settings();
                    let key = found.email.to_ascii_lowercase();
                    Some(AccountLook {
                        rename_title: gettext("Name This Account"),
                        rename_body: gettext(
                            "The sidebar shows the name instead of the address. Leave it empty for the address.",
                        ),
                        name: settings.account_names.get(&found.email).cloned().unwrap_or_default(),
                        placeholder: found.email.clone(),
                        colors: (0..PALETTE.len())
                            .map(|i| ColorChoice {
                                index: i as u32,
                                name: palette_name(i),
                                hex: PALETTE[i].to_string(),
                            })
                            .collect(),
                        selected_color: settings
                            .account_colors
                            .get(&key)
                            .or_else(|| settings.account_colors.get(&found.email))
                            .map(|i| *i as u32),
                    })
                })
            },
        )
        .await
    }

    /// Names the account in the sidebar. Blank goes back to the address.
    pub async fn rename_account(&self, account: i64, name: String) -> Result<(), FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let found = owned
                    .core
                    .read(move |c| mailrs_store::accounts::account(c, account))
                    .await
                    .ok()
                    .flatten();
                if let Some(found) = found {
                    owned.change_settings(Change::AccountName {
                        email: found.email,
                        name: name.trim().to_string(),
                    });
                }
            })
        })
        .await
    }

    /// Gives the account the palette color at `index`.
    pub async fn set_account_color(&self, account: i64, index: u32) -> Result<(), FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                if index as usize >= PALETTE.len() {
                    return;
                }
                let found = owned
                    .core
                    .read(move |c| mailrs_store::accounts::account(c, account))
                    .await
                    .ok()
                    .flatten();
                if let Some(found) = found {
                    owned.change_settings(Change::AccountColor {
                        email: found.email,
                        index: index as usize,
                    });
                }
            })
        })
        .await
    }

    /// The question before `account` goes, with what its removal loses and
    /// any messages the server holds to send later.
    pub async fn remove_question(&self, account: i64) -> Result<Option<RemoveQuestion>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Option<RemoveQuestion>> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, account))
                        .await
                        .ok()
                        .flatten()?;
                    // What a POP3 account's removal loses depends on whether
                    // its setting has already taken mail off the server.
                    let remove = if found.provider == Provider::Pop3 {
                        owned
                            .core
                            .read(move |c| mailrs_store::accounts::pop3_remove(c, account))
                            .await
                            .unwrap_or(RemoveSetting::Downloaded)
                    } else {
                        RemoveSetting::Never
                    };
                    let (outbox, id) = (owned.core.outbox(), found.id);
                    // Not knowing is not zero: removing the account then
                    // would leave the server to send what it holds.
                    let held = match owned
                        .core
                        .call(async move { outbox.held_count(id).await })
                        .await
                    {
                        Ok(held) => held,
                        Err(err) => {
                            return Some(RemoveQuestion {
                                title: fill(
                                    &gettext("Remove {account}?"),
                                    &[("account", &found.email)],
                                ),
                                body: with_reason(
                                    &gettext("Could not check for messages the server holds to send later, so {account} stays: {reason}"),
                                    &err,
                                    &[("account", &found.email)],
                                ),
                                confirm: String::new(),
                            });
                        }
                    };
                    let mut body = mailrs_client::offered::remove_account_body(&found, remove);
                    if let Some(line) = mailrs_client::offered::held_back_line(held) {
                        body = format!("{body}\n\n{line}");
                    }
                    Some(RemoveQuestion {
                        title: fill(&gettext("Remove {account}?"), &[("account", &found.email)]),
                        body,
                        confirm: gettext("Remove"),
                    })
                })
            },
        )
        .await
    }

    /// Removes the account. Messages the server holds to send later are
    /// called back first; when some stay, the answer asks again, and
    /// `anyway` goes ahead regardless.
    pub async fn remove_account(
        &self,
        account: i64,
        anyway: bool,
    ) -> Result<RemoveAnswer, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, RemoveAnswer> {
            Box::pin(async move {
                let Some(found) = owned
                    .core
                    .read(move |c| mailrs_store::accounts::account(c, account))
                    .await
                    .ok()
                    .flatten()
                else {
                    return RemoveAnswer::Nothing;
                };
                let (outbox, id) = (owned.core.outbox(), found.id);
                let counted = owned
                    .core
                    .call({
                        let outbox = outbox.clone();
                        async move { outbox.held_count(id).await }
                    })
                    .await
                    .map_err(|err| err.to_string());
                match removal_step(counted, anyway) {
                    Step::Stay(reason) => {
                        return RemoveAnswer::Failed {
                            line: with_reason(
                                &gettext("Could not check for messages the server holds to send later, so {account} stays: {reason}"),
                                &reason,
                                &[("account", &found.email)],
                            ),
                        };
                    }
                    Step::CallBack(held) => {
                        let left = owned
                            .core
                            .call(async move { outbox.call_back_account(id).await })
                            .await
                            .unwrap_or(held);
                        if left > 0 {
                            return RemoveAnswer::StillHeld {
                                question: RemoveQuestion {
                                    title: fill(
                                        &gettext("Remove {account}?"),
                                        &[("account", &found.email)],
                                    ),
                                    body: mailrs_client::offered::still_held_line(left),
                                    confirm: gettext("Remove Anyway"),
                                },
                            };
                        }
                    }
                    Step::Remove => {}
                }
                let email = found.email.clone();
                match owned.core.remove_account(found).await {
                    Ok(()) => {
                        owned.accounts_changed();
                        owned.listener.changed(crate::events::EngineEvent::AccountsChanged);
                        RemoveAnswer::Removed {
                            line: fill(&gettext("Removed {account}"), &[("account", &email)]),
                        }
                    }
                    Err(err) => RemoveAnswer::Failed {
                        line: with_reason(
                            &gettext("Could not remove {account}: {reason}"),
                            &err,
                            &[("account", &email)],
                        ),
                    },
                }
            })
        })
        .await
    }
}

/// What a removal does next, given what the server holds to send later.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Not knowing is not zero: removing the account then would leave the
    /// server to send what it holds, so the account stays.
    Stay(String),
    CallBack(usize),
    Remove,
}

fn removal_step(held: Result<usize, String>, anyway: bool) -> Step {
    match held {
        Err(reason) => Step::Stay(reason),
        Ok(held) if held > 0 && !anyway => Step::CallBack(held),
        Ok(_) => Step::Remove,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_that_failed_keeps_the_account() {
        assert_eq!(
            removal_step(Err("offline".into()), false),
            Step::Stay("offline".into())
        );
        // Going ahead anyway does not make an unknown count zero.
        assert_eq!(
            removal_step(Err("offline".into()), true),
            Step::Stay("offline".into())
        );
    }

    #[test]
    fn held_messages_are_called_back_unless_the_person_went_ahead() {
        assert_eq!(removal_step(Ok(2), false), Step::CallBack(2));
        assert_eq!(removal_step(Ok(2), true), Step::Remove);
        assert_eq!(removal_step(Ok(0), false), Step::Remove);
    }
}
