//! Keeps the address books read. A read happens at start, every hour, when
//! Contacts opens and after a setting asks for one; the book leaves a copy
//! read within the last few hours alone, so a tick with nothing to do costs
//! one store read per account. What a read finds goes to whoever listens
//! ([`Ears`]): the GTK app and the Mac app's owner each answer in their
//! own way.

use std::cell::RefCell;
use std::time::Duration;

use mailrs_domain::AccountId;

use crate::settings::carry::Books;

/// How often the owner reads the books on its own.
pub const HOUR: Duration = Duration::from_secs(60 * 60);

/// Who hears what a read found.
pub trait Ears {
    /// Google would not hand the account's contacts over until the person
    /// grants the permission. Said only for a read the person asked for.
    fn needs_permission(&self, account: AccountId);
    /// Google says the People API is switched off in the person's own
    /// project. `ask` says the read was asked for, not a tick.
    fn api_off(&self, service: &str, enable_url: &str, ask: bool);
    /// The banner for a switched-off API went up or came down: read
    /// [`Keeper::off`].
    fn banner(&self);
    /// A read worked: the contacts shown, and the suggestions a composer
    /// offers, read again.
    fn changed(&self);
}

/// The keeper: one per app.
pub struct Keeper<E: Ears> {
    ears: E,
    /// The switched-off API's name and enable page, until a read works.
    off: RefCell<Option<(String, String)>>,
}

impl<E: Ears> Keeper<E> {
    pub fn new(ears: E) -> Self {
        Self {
            ears,
            off: RefCell::new(None),
        }
    }

    /// The service and the page that turns it on, while the People API is
    /// off in the person's project.
    pub fn off(&self) -> Option<(String, String)> {
        self.off.borrow().clone()
    }

    /// Reads the stale books of `accounts`, the ones whose contacts are
    /// switched on. With `ask`, a missing permission is said so the person
    /// can grant it.
    pub async fn read(&self, books: &impl Books, accounts: &[AccountId], ask: bool) {
        if accounts.is_empty() {
            return;
        }
        match books.refresh_stale(accounts).await {
            Ok(refreshed) => {
                if ask {
                    for account in &refreshed.needs_permission {
                        self.ears.needs_permission(*account);
                    }
                }
                // A People API switched off in the Google Cloud project
                // refuses before Google can ask for the permission, so the
                // person has to hear what to turn on.
                if let Some((service, url)) = refreshed.api_off {
                    self.ears.api_off(&service, &url, ask);
                    *self.off.borrow_mut() = Some((service, url));
                    self.ears.banner();
                } else if refreshed.failed.is_empty() && self.off.borrow_mut().take().is_some() {
                    self.ears.banner();
                }
                self.ears.changed();
                if refreshed.contacts > 0 || refreshed.photos > 0 {
                    tracing::info!(
                        contacts = refreshed.contacts,
                        photos = refreshed.photos,
                        "read the address book"
                    );
                }
            }
            Err(err) => tracing::warn!(error = %err, "could not read the address books"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use mailrs_sync::contacts::Refreshed;

    use super::*;

    #[derive(Default)]
    struct Books {
        calls: RefCell<Vec<Vec<AccountId>>>,
        refused: Vec<AccountId>,
        failed: Vec<AccountId>,
        api_off: bool,
        brought: usize,
    }

    impl crate::settings::carry::Books for Books {
        async fn refresh_stale(&self, accounts: &[AccountId]) -> anyhow::Result<Refreshed> {
            self.calls.borrow_mut().push(accounts.to_vec());
            Ok(Refreshed {
                contacts: self.brought,
                photos: 0,
                needs_permission: self.refused.clone(),
                failed: self.failed.clone(),
                api_off: self
                    .api_off
                    .then(|| ("People API".into(), "https://console.example/enable".into())),
            })
        }

        async fn forget(&self, _account: AccountId) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct Heard {
        said: RefCell<Vec<String>>,
    }

    impl Ears for &Heard {
        fn needs_permission(&self, account: AccountId) {
            self.said.borrow_mut().push(format!("permission {account}"));
        }

        fn api_off(&self, service: &str, _enable_url: &str, ask: bool) {
            self.said.borrow_mut().push(format!("off {service} {ask}"));
        }

        fn banner(&self) {
            self.said.borrow_mut().push("banner".into());
        }

        fn changed(&self) {
            self.said.borrow_mut().push("changed".into());
        }
    }

    /// A keeper that has read once; the test owns what it heard for its
    /// whole run.
    fn read(books: &Books, accounts: &[AccountId], ask: bool) -> Keeper<&'static Heard> {
        let heard: &'static Heard = Box::leak(Box::default());
        let keeper = Keeper::new(heard);
        futures::executor::block_on(keeper.read(books, accounts, ask));
        keeper
    }

    fn said(keeper: &Keeper<&Heard>) -> Vec<String> {
        keeper.ears.said.borrow().clone()
    }

    #[test]
    fn a_read_with_ask_tells_each_refused_account() {
        let books = Books {
            refused: vec![2, 3],
            ..Books::default()
        };
        let keeper = read(&books, &[1, 2, 3], true);
        assert_eq!(said(&keeper), ["permission 2", "permission 3", "changed"]);
    }

    #[test]
    fn a_read_without_ask_tells_nobody() {
        let books = Books {
            refused: vec![2],
            ..Books::default()
        };
        let keeper = read(&books, &[2], false);
        assert_eq!(said(&keeper), ["changed"]);
    }

    #[test]
    fn an_api_off_error_keeps_the_banner_up_until_a_read_works() {
        let heard: &'static Heard = Box::leak(Box::default());
        let keeper = Keeper::new(heard);
        let off = Books {
            failed: vec![1],
            api_off: true,
            ..Books::default()
        };
        futures::executor::block_on(keeper.read(&off, &[1], true));
        assert_eq!(
            keeper.off(),
            Some(("People API".into(), "https://console.example/enable".into()))
        );
        assert_eq!(
            *heard.said.borrow(),
            ["off People API true", "banner", "changed"]
        );
        let offline = Books {
            failed: vec![1],
            ..Books::default()
        };
        futures::executor::block_on(keeper.read(&offline, &[1], false));
        assert!(keeper.off().is_some(), "a failed read says nothing of it");
        heard.said.borrow_mut().clear();
        futures::executor::block_on(keeper.read(&Books::default(), &[1], false));
        assert_eq!(keeper.off(), None);
        assert_eq!(*heard.said.borrow(), ["banner", "changed"]);
    }

    #[test]
    fn nothing_to_read_does_nothing() {
        let books = Books::default();
        let keeper = read(&books, &[], true);
        assert!(books.calls.borrow().is_empty());
        assert!(said(&keeper).is_empty());
    }

    #[test]
    fn another_error_says_nothing_to_the_person() {
        struct Broken;
        impl crate::settings::carry::Books for Broken {
            async fn refresh_stale(&self, _: &[AccountId]) -> anyhow::Result<Refreshed> {
                Err(anyhow::anyhow!("offline"))
            }
            async fn forget(&self, _: AccountId) -> anyhow::Result<()> {
                Ok(())
            }
        }
        let heard: &'static Heard = Box::leak(Box::default());
        let keeper = Keeper::new(heard);
        futures::executor::block_on(keeper.read(&Broken, &[1], true));
        assert!(heard.said.borrow().is_empty());
        assert_eq!(keeper.off(), None);
    }
}
