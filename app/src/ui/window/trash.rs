//! Emptying one account's Trash or Junk, or every account named by the
//! unified one.

use super::*;

/// The words of one emptying, since each string needs its own literal for
/// translation.
struct Words {
    heading: String,
    body: String,
    verb: String,
    working: String,
    failed: String,
    deleted: fn(usize, &str) -> String,
}

impl Words {
    fn of(which: Emptiable) -> Words {
        match which {
            Emptiable::Junk => Words {
                heading: gettext("Empty Junk?"),
                body: gettext(
                    "Permanently delete every message in Junk for these accounts, including older mail not stored on this computer? This cannot be undone.\n\n{accounts}",
                ),
                verb: gettext("Empty Junk"),
                working: gettext("Emptying Junk…"),
                failed: gettext("Could not empty Junk for {account}: {reason}"),
                deleted: |count, account| {
                    fill_plural(
                        "Deleted {count} message from Junk for {account}",
                        "Deleted {count} messages from Junk for {account}",
                        count,
                        &[("account", account), ("count", &count.to_string())],
                    )
                },
            },
            Emptiable::Trash => Words {
                heading: gettext("Empty Trash?"),
                body: gettext(
                    "Permanently delete every message in Trash for these accounts, including older mail not stored on this computer? This cannot be undone.\n\n{accounts}",
                ),
                verb: gettext("Empty Trash"),
                working: gettext("Emptying Trash…"),
                failed: gettext("Could not empty Trash for {account}: {reason}"),
                deleted: |count, account| {
                    fill_plural(
                        "Deleted {count} message from Trash for {account}",
                        "Deleted {count} messages from Trash for {account}",
                        count,
                        &[("account", account), ("count", &count.to_string())],
                    )
                },
            },
        }
    }
}

impl MainWindow {
    pub(super) fn install_empty_trash(self: &Rc<Self>) {
        for (name, which) in [
            ("empty-trash", Emptiable::Trash),
            ("empty-junk", Emptiable::Junk),
        ] {
            let action = gio::SimpleAction::new(
                name,
                Some(&glib::VariantType::new("mx").expect("valid type")),
            );
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, parameter| {
                if let (Some(win), Some(account)) = (
                    weak.upgrade(),
                    parameter.and_then(|p| p.get::<Option<AccountId>>()),
                ) {
                    win.empty_folder(which, account);
                }
            });
            self.actions.add_action(&action);
        }
    }

    fn empty_folder(self: &Rc<Self>, which: Emptiable, account_id: Option<AccountId>) {
        let words = Words::of(which);
        if self.emptying.replace(true) {
            return;
        }
        // Capture the accounts before asking; a later selection changes no scope.
        // An account whose server has no such folder has nothing to empty.
        let actions = self.core.actions();
        let accounts: Vec<_> = self
            .mail_accounts()
            .into_iter()
            .filter(|account| account_id.is_none_or(|id| id == account.id))
            .filter(|account| actions.has_mailbox(account.id, which))
            .collect();
        if accounts.is_empty() {
            self.emptying.set(false);
            return;
        }
        let names = accounts
            .iter()
            .map(|account| account.email.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let question = confirm(
            &words.heading,
            &fill(&words.body, &[("accounts", &names)]),
            &words.verb,
            Tone::Destructive,
        );
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if question.ask(&this.window).await {
                this.toast(&words.working);
                let ids: Vec<_> = accounts.iter().map(|a| a.id).collect();
                let results = this
                    .core
                    .call(async move {
                        Ok::<_, mailrs_sync::SyncError>(actions.empty_all(&ids, which).await)
                    })
                    .await;
                this.core.forget_remote();
                this.listing.reload_remote();
                this.listing.everything();
                this.refresh_counts();
                this.refresh_open_threads(|id, _| accounts.iter().any(|a| a.id == id));
                let results = match results {
                    Ok(results) => results,
                    Err(error) => {
                        this.toast(&fill(
                            &words.failed,
                            &[("account", &names), ("reason", &error.to_string())],
                        ));
                        this.emptying.set(false);
                        return;
                    }
                };
                let mut permission_needed = Vec::new();
                for (account, result) in accounts.into_iter().zip(results) {
                    match result {
                        Ok(Permitted::Done(outcome)) => {
                            if outcome.needs_permission {
                                permission_needed.push(account.clone());
                            }
                            match outcome.error.as_deref() {
                                Some(error) => this.toast(&fill(
                                    &words.failed,
                                    &[("account", &account.email), ("reason", error)],
                                )),
                                None => {
                                    this.toast(&(words.deleted)(outcome.deleted, &account.email))
                                }
                            }
                        }
                        Ok(Permitted::NeedsPermission) => {
                            this.toast(&fill(
                                &words.failed,
                                &[
                                    ("account", &account.email),
                                    (
                                        "reason",
                                        &mailrs_sync::BackendError::NeedsPermission.to_string(),
                                    ),
                                ],
                            ));
                            permission_needed.push(account);
                        }
                        Err(error) => this.toast(&fill(
                            &words.failed,
                            &[("account", &account.email), ("reason", &error.to_string())],
                        )),
                    }
                }
                for account in permission_needed {
                    if permission::ask(
                        &this.window,
                        account.id,
                        &account.email,
                        account.provider,
                        Permission::Delete,
                        Occasion::Needed,
                    )
                    .await
                    {
                        this.grant(account.email);
                    }
                }
            }
            this.emptying.set(false);
        });
    }
}
