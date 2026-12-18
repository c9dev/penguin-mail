//! The inbox's category tabs and Categorize Sender for Swift. The words and
//! the rules are `mailrs_client::categories` and `mailrs_client::offered`.

use std::rc::Rc;

use mailrs_client::add_account::post::Browser;
use mailrs_client::categories as words;
use mailrs_client::permission::{Occasion, Permission};
use mailrs_domain::{Account, AccountId, Category};

use crate::owner::Owned;
use crate::setup::BrowserKind;

/// An inbox slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CategoryKind {
    All,
    Primary,
    Updates,
    Promotions,
    Social,
    Focused,
    Other,
}

impl From<Category> for CategoryKind {
    fn from(category: Category) -> CategoryKind {
        match category {
            Category::All => CategoryKind::All,
            Category::Primary => CategoryKind::Primary,
            Category::Updates => CategoryKind::Updates,
            Category::Promotions => CategoryKind::Promotions,
            Category::Social => CategoryKind::Social,
            Category::Focused => CategoryKind::Focused,
            Category::Other => CategoryKind::Other,
        }
    }
}

impl From<CategoryKind> for Category {
    fn from(kind: CategoryKind) -> Category {
        match kind {
            CategoryKind::All => Category::All,
            CategoryKind::Primary => Category::Primary,
            CategoryKind::Updates => Category::Updates,
            CategoryKind::Promotions => Category::Promotions,
            CategoryKind::Social => Category::Social,
            CategoryKind::Focused => Category::Focused,
            CategoryKind::Other => Category::Other,
        }
    }
}

/// One tab, with the words a screen reader and the badge use.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CategoryChipData {
    pub category: CategoryKind,
    pub title: String,
    pub spoken: String,
    /// Empty with nothing unread.
    pub badge: String,
}

impl From<words::Chip> for CategoryChipData {
    fn from(chip: words::Chip) -> CategoryChipData {
        CategoryChipData {
            category: chip.category.into(),
            title: chip.title,
            spoken: chip.spoken,
            badge: chip.badge,
        }
    }
}

/// The switcher over the inbox, with the tab Rust has chosen.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CategoryBarData {
    pub chips: Vec<CategoryChipData>,
    pub selected: CategoryKind,
}

/// How Categorize Sender ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CategorizeAnswer {
    /// The sender's mail moved and the rule was made. `line` is the toast.
    Done {
        line: String,
    },
    /// The mail moved, but Gmail wants the settings permission before it
    /// sorts new mail. Grant Access signs in through `browser` again.
    NeedsPermission {
        line: String,
        account: i64,
        heading: String,
        body: String,
        browser: BrowserKind,
    },
    Failed {
        line: String,
    },
}

/// The slices Categorize Sender offers for `account`.
pub(crate) fn choices(owned: &Owned, account: AccountId) -> Vec<CategoryChipData> {
    let running = owned.core.account(account);
    let offers = mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()));
    mailrs_client::offered::categorize_choices(offers)
        .into_iter()
        .map(|category| CategoryChipData {
            category: category.into(),
            title: category.name(),
            spoken: category.name(),
            badge: String::new(),
        })
        .collect()
}

/// Moves `email`'s stored conversations in `account` into `category`, plus
/// the thread `also`, and sorts their future mail there.
pub(crate) async fn categorize(
    owned: &Rc<Owned>,
    account: AccountId,
    email: String,
    who: String,
    also: Option<String>,
    category: Category,
) -> CategorizeAnswer {
    let actions = owned.core.actions();
    let asked = email.clone();
    let made = owned
        .core
        .call(async move {
            Ok::<_, std::convert::Infallible>(
                actions
                    .categorize_sender(account, &asked, also.as_deref(), category)
                    .await,
            )
        })
        .await;
    let mailrs_sync::Categorized { moved, sorted } = match made {
        Ok(made) => made,
        Err(err) => {
            return CategorizeAnswer::Failed {
                line: err.to_string(),
            };
        }
    };
    // Moving mail between categories can add rows to a Gmail folder, and
    // only a fresh search shows them.
    owned.core.forget_remote();
    let lists: Vec<_> = owned.lists.borrow().values().cloned().collect();
    for list in lists {
        list.reload_remote();
    }
    let said = words::said(&who, category, moved.first_error(), &sorted);
    // A failed move is the first thing to say; the rule's line follows.
    let line = match (&said.first_error, said.failed) {
        (Some(error), _) if !said.needs_permission => format!("{error}. {}", said.line),
        _ => said.line.clone(),
    };
    if said.needs_permission {
        let account = permission_account(owned, account).await;
        if let Some(account) = account {
            let wording =
                Permission::Settings.wording(Occasion::Needed, &account.email, account.provider);
            return CategorizeAnswer::NeedsPermission {
                line,
                account: account.id,
                heading: mailrs_domain::translate::gettext("Allow Categorize Sender"),
                body: wording.body,
                browser: Browser::of(account.provider)
                    .map(|b| match b {
                        Browser::Microsoft => BrowserKind::Microsoft,
                        _ => BrowserKind::Google,
                    })
                    .unwrap_or(BrowserKind::Google),
            };
        }
    }
    CategorizeAnswer::Done { line }
}

pub(crate) async fn permission_account(owned: &Rc<Owned>, id: AccountId) -> Option<Account> {
    let settings = owned.settings.settings();
    let read = crate::accounts::read(&owned.core, &settings).await.ok()?;
    read.mail.into_iter().map(|(a, _)| a).find(|a| a.id == id)
}
