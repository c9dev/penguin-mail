//! Import from Gmail, under a Gmail account's signature box: the signature
//! Gmail holds for the account's default address, and the line that says
//! how the import went. Both front ends show that line as a toast.

use mailrs_domain::AccountId;
use mailrs_domain::translate::{gettext, with_reason};

use crate::core::Core;

/// How an import went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    /// The signature to put in the box, when Gmail had one.
    pub text: Option<String>,
    /// What to tell the person.
    pub line: String,
}

/// Asks Gmail for the signature of `account`'s default address.
pub async fn import(core: &Core, account: AccountId) -> Imported {
    if core.account(account).is_none() {
        return Imported {
            text: None,
            line: gettext("This account is not syncing yet"),
        };
    }
    let settings = core.gmail_settings();
    let found = core
        .call(async move { settings.signature(account).await })
        .await;
    match found {
        // Gmail hands the signature over as text, and text whose HTML was
        // escaped reads as HTML again here. A picture it names on this
        // computer would go out with every message, so such a signature
        // stays out, as one the assistant offers does.
        Ok(Some(text)) if crate::compose::signature_names_local_file(&text) => Imported {
            text: None,
            line: gettext(
                "Gmail's signature shows a picture from a file on this computer, so it was not imported",
            ),
        },
        Ok(Some(text)) => Imported {
            text: Some(text),
            line: gettext("Imported the signature from Gmail"),
        },
        Ok(None) => Imported {
            text: None,
            line: gettext("Gmail has no signature for this account"),
        },
        Err(err) => Imported {
            text: None,
            line: with_reason(&gettext("Could not import: {reason}"), &err, &[]),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::PoisonError;
    use std::time::Duration;

    use super::*;
    use crate::core::tests::DEMO;

    /// The demo core and its Gmail account, once that account runs.
    fn gmail(core: &Core) -> (AccountId, std::sync::Arc<mailrs_sync::fake::FakeGmail>) {
        let accounts =
            futures::executor::block_on(core.read(mailrs_store::accounts::list_accounts))
                .expect("the demo lists its accounts");
        let (id, fake) = accounts
            .iter()
            .find_map(|a| Some((a.id, core.demo_gmail(a.id)?)))
            .expect("the demo has a Gmail account");
        for _ in 0..400 {
            if core.account(id).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        (id, fake)
    }

    #[test]
    fn gmail_s_signature_comes_in_and_says_so() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let (id, fake) = gmail(&core);
        fake.with(|state| state.signature = Some("Dana Reyes\nExample".into()));
        let some = futures::executor::block_on(import(&core, id));
        assert_eq!(some.text.as_deref(), Some("Dana Reyes\nExample"));
        assert_eq!(some.line, "Imported the signature from Gmail");
        fake.with(|state| state.signature = None);
        let none = futures::executor::block_on(import(&core, id));
        assert_eq!(none.text, None);
        assert_eq!(none.line, "Gmail has no signature for this account");
    }

    #[test]
    fn a_signature_that_names_a_file_here_stays_out() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let (id, fake) = gmail(&core);
        // Typed into Gmail as text, so Gmail keeps it escaped.
        fake.with(|state| {
            state.signature = Some("<p>Dana <img src=\"/Users/dana/secret.png\"></p>".into())
        });
        let imported = futures::executor::block_on(import(&core, id));
        assert_eq!(imported.text, None);
        assert!(
            imported.line.contains("file on this computer"),
            "{}",
            imported.line
        );
        fake.with(|state| {
            state.signature = Some("<p>Dana <img src=\"https://example.com/logo.png\"></p>".into())
        });
        let web = futures::executor::block_on(import(&core, id));
        assert!(
            web.text.is_some(),
            "a picture from the web is fine: {}",
            web.line
        );
    }

    #[test]
    fn an_account_that_is_not_running_imports_nothing() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let imported = futures::executor::block_on(import(&core, 9999));
        assert_eq!(imported.text, None);
        assert_eq!(imported.line, "This account is not syncing yet");
    }

    #[test]
    fn a_failure_gives_the_reason() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let (id, fake) = gmail(&core);
        fake.fail_call(
            "users.settings.sendAs.list",
            0,
            mailrs_gmail::GmailError::MissingScope,
        );
        let imported = futures::executor::block_on(import(&core, id));
        assert_eq!(imported.text, None);
        assert!(
            imported.line.starts_with("Could not import: "),
            "{}",
            imported.line
        );
    }
}
