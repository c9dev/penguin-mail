//! Making, renaming, coloring, moving and deleting an account's labels or
//! folders, and Manage Folders, for Swift. The words and the placing are
//! `mailrs_client::filing` and `mailrs_client::sidebar::tree`.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::filing::organize as words;
use mailrs_client::filing::subscriptions::{self, Check, Sends};
use mailrs_client::offered::{Filing, offers_for};
use mailrs_client::sidebar::tree::{self, Zone};
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{AccountId, Label};
use mailrs_sync::services::imap::FolderSubscription;

use crate::actions::QuestionData;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// Lets this crate's tests hold an answer back until the sheet closed.
#[cfg(feature = "fake")]
pub trait OrganizeHold: Send + Sync {
    /// Awaited once the work is done and before the answer is formed.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
pub trait ManageFoldersHold: Send + Sync {
    /// Awaited once the folders are read and before they are answered.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type OrganizeHolding = Arc<dyn OrganizeHold>;
#[cfg(not(feature = "fake"))]
type OrganizeHolding = std::convert::Infallible;
#[cfg(feature = "fake")]
type FoldersHolding = Arc<dyn ManageFoldersHold>;
#[cfg(not(feature = "fake"))]
type FoldersHolding = std::convert::Infallible;

static NEXT: AtomicU64 = AtomicU64::new(0);

pub(crate) struct OpenOrganize {
    account: AccountId,
    closed: Cell<bool>,
    #[cfg(feature = "fake")]
    hold: Option<OrganizeHolding>,
}

pub(crate) struct OpenFolders {
    account: AccountId,
    closed: Cell<bool>,
    folders: RefCell<Vec<FolderSubscription>>,
    expanded: RefCell<HashSet<String>>,
    query: RefCell<String>,
    sends: RefCell<Sends>,
    #[cfg(feature = "fake")]
    hold: Option<FoldersHolding>,
}

/// A sheet that asks for a name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NameFormData {
    pub heading: String,
    pub body: Option<String>,
    pub placeholder: String,
    pub start: String,
    pub verb: String,
}

impl From<words::NameForm> for NameFormData {
    fn from(form: words::NameForm) -> Self {
        NameFormData {
            heading: form.heading,
            body: form.body,
            placeholder: form.placeholder,
            start: form.start,
            verb: form.verb,
        }
    }
}

/// How a change to a label or folder ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum OrganizeAnswer {
    /// It worked; `line` says so when there is something to say.
    Done { line: Option<String> },
    /// Rust turned it down before asking the server.
    Refused { line: String },
    /// The server turned it down.
    Failed { line: String },
    /// The sheet was closed or the label is gone.
    Nothing,
}

/// What a row's box can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FolderCheckKind {
    Toggle,
    AlwaysShown,
    /// A parent that holds no mail, listed for the folders under it.
    None,
}

/// One row of Manage Folders.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FolderLineData {
    /// The server's name, which a subscription takes.
    pub id: String,
    pub path: String,
    /// What the row shows: the last part of the path, or all of it in a
    /// search.
    pub name: String,
    pub depth: u32,
    pub check: FolderCheckKind,
    pub on: bool,
    pub children: bool,
    pub expanded: bool,
    /// What a screen reader says for the box.
    pub spoken: String,
    /// And for the arrow that opens or closes it.
    pub arrow: String,
}

/// What Manage Folders shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoldersPageData {
    pub title: String,
    pub explanation: String,
    pub search_placeholder: String,
    pub rows: Vec<FolderLineData>,
    /// Why the folders could not be listed.
    pub problem: Option<String>,
    pub empty: String,
}

/// A sheet over an account's labels or folders. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct OrganizeHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

/// A Manage Folders sheet. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct ManageFoldersHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

fn filing_of(owned: &Owned, account: AccountId) -> Filing {
    Filing::of([offers_for(
        owned
            .core
            .account(account)
            .as_ref()
            .map(|sync| sync.services()),
    )])
}

async fn labels_of(
    owned: &Owned,
    account: AccountId,
) -> (Vec<Label>, std::collections::HashMap<String, i64>) {
    owned
        .core
        .read(move |c| {
            Ok((
                mailrs_store::labels::list_labels(c, account)?,
                mailrs_store::labels::positions(c, account)?,
            ))
        })
        .await
        .unwrap_or_default()
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the label sheets of `account`, or nothing when it is gone.
    pub async fn open_organize(
        self: Arc<Self>,
        account: i64,
    ) -> Result<Option<Arc<OrganizeHandle>>, FfiError> {
        self.open_organize_with(account, None).await
    }

    /// Opens Manage Folders for an IMAP `account`, or nothing for another.
    pub async fn open_manage_folders(
        self: Arc<Self>,
        account: i64,
    ) -> Result<Option<Arc<ManageFoldersHandle>>, FfiError> {
        self.open_folders_with(account, None).await
    }
}

impl PenguinMail {
    #[cfg(feature = "fake")]
    pub async fn open_organize_holding(
        self: Arc<Self>,
        account: i64,
        hold: Arc<dyn OrganizeHold>,
    ) -> Result<Option<Arc<OrganizeHandle>>, FfiError> {
        self.open_organize_with(account, Some(hold)).await
    }

    #[cfg(feature = "fake")]
    pub async fn open_manage_folders_holding(
        self: Arc<Self>,
        account: i64,
        hold: Arc<dyn ManageFoldersHold>,
    ) -> Result<Option<Arc<ManageFoldersHandle>>, FfiError> {
        self.open_folders_with(account, Some(hold)).await
    }

    async fn open_organize_with(
        self: Arc<Self>,
        account: i64,
        hold: Option<OrganizeHolding>,
    ) -> Result<Option<Arc<OrganizeHandle>>, FfiError> {
        let key = NEXT.fetch_add(1, Ordering::Relaxed);
        let opened = self
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, account))
                        .await
                        .ok()
                        .flatten();
                    if !found.is_some_and(|a| a.provider.serves_mail()) {
                        return false;
                    }
                    #[cfg(not(feature = "fake"))]
                    let _ = hold;
                    owned.organizing.borrow_mut().insert(
                        key,
                        Rc::new(OpenOrganize {
                            account,
                            closed: Cell::new(false),
                            #[cfg(feature = "fake")]
                            hold,
                        }),
                    );
                    true
                })
            })
            .await?;
        Ok(opened.then(|| {
            Arc::new(OrganizeHandle {
                mail: Arc::downgrade(&self),
                key,
            })
        }))
    }

    async fn open_folders_with(
        self: Arc<Self>,
        account: i64,
        hold: Option<FoldersHolding>,
    ) -> Result<Option<Arc<ManageFoldersHandle>>, FfiError> {
        let key = NEXT.fetch_add(1, Ordering::Relaxed);
        let opened = self
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, account))
                        .await
                        .ok()
                        .flatten();
                    if !found.is_some_and(|a| a.provider == mailrs_domain::Provider::Imap) {
                        return false;
                    }
                    #[cfg(not(feature = "fake"))]
                    let _ = hold;
                    owned.managing.borrow_mut().insert(
                        key,
                        Rc::new(OpenFolders {
                            account,
                            closed: Cell::new(false),
                            folders: RefCell::default(),
                            expanded: RefCell::default(),
                            query: RefCell::default(),
                            sends: RefCell::default(),
                            #[cfg(feature = "fake")]
                            hold,
                        }),
                    );
                    true
                })
            })
            .await?;
        Ok(opened.then(|| {
            Arc::new(ManageFoldersHandle {
                mail: Arc::downgrade(&self),
                key,
            })
        }))
    }
}

impl OrganizeHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }

    /// Runs `work` on the owner with the open sheet, or answers `none`.
    async fn with<T: Send + 'static>(
        &self,
        none: T,
        work: impl FnOnce(Rc<Owned>, Rc<OpenOrganize>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, T> {
                Box::pin(async move {
                    let Some(open) = owned.organizing.borrow().get(&key).cloned() else {
                        return none;
                    };
                    work(owned, open).await
                })
            })
            .await
    }
}

#[cfg(feature = "fake")]
async fn held_organize(open: &OpenOrganize) {
    if let Some(hold) = &open.hold
        && let Some(wait) = hold.answering()
    {
        wait.await;
    }
}

#[cfg(not(feature = "fake"))]
async fn held_organize(_open: &OpenOrganize) {}

#[uniffi::export]
impl OrganizeHandle {
    /// The sheet for a new label or folder, nested under `parent` (a
    /// label id) when given.
    pub async fn new_form(&self, parent: Option<String>) -> Result<NameFormData, FfiError> {
        self.with(
            words::new_form(Filing::Labels, None).into(),
            move |owned, open| {
                Box::pin(async move {
                    let (labels, _) = labels_of(&owned, open.account).await;
                    let under = parent
                        .and_then(|id| labels.iter().find(|l| l.id == id).map(|l| l.name.clone()));
                    words::new_form(filing_of(&owned, open.account), under.as_deref()).into()
                })
            },
        )
        .await
    }

    /// Makes a label or folder called `name`.
    pub async fn create(&self, name: String) -> Result<OrganizeAnswer, FfiError> {
        self.with(OrganizeAnswer::Nothing, move |owned, open| {
            Box::pin(async move {
                let wanted = name.trim().to_string();
                if wanted.is_empty() {
                    return OrganizeAnswer::Nothing;
                }
                let filing = filing_of(&owned, open.account);
                let Some(sync) = owned.core.account(open.account) else {
                    return OrganizeAnswer::Failed {
                        line: words::not_connected(),
                    };
                };
                let shown = wanted.clone();
                let made = owned
                    .core
                    .call_for(
                        open.account,
                        async move { sync.create_label(&wanted).await },
                    )
                    .await;
                held_organize(&open).await;
                match made {
                    _ if open.closed.get() => OrganizeAnswer::Nothing,
                    Ok(_) => OrganizeAnswer::Done {
                        line: Some(words::created_line(&shown)),
                    },
                    Err(err) => OrganizeAnswer::Failed {
                        line: with_reason(&filing.create_failed(), &err, &[]),
                    },
                }
            })
        })
        .await
    }

    /// The sheet that renames label `id`.
    pub async fn rename_form(&self, id: String) -> Result<Option<NameFormData>, FfiError> {
        self.with(None, move |owned, open| {
            Box::pin(async move {
                let (labels, _) = labels_of(&owned, open.account).await;
                let label = labels.iter().find(|l| l.id == id)?;
                Some(words::rename_form(filing_of(&owned, open.account), &label.name).into())
            })
        })
        .await
    }

    /// Renames label `id` to `name`; labels nested under it move along.
    pub async fn rename(&self, id: String, name: String) -> Result<OrganizeAnswer, FfiError> {
        self.with(OrganizeAnswer::Nothing, move |owned, open| {
            Box::pin(async move {
                let wanted = name.trim().to_string();
                let (labels, _) = labels_of(&owned, open.account).await;
                let Some(current) = labels.iter().find(|l| l.id == id) else {
                    return OrganizeAnswer::Nothing;
                };
                if wanted.is_empty() || wanted == current.name {
                    return OrganizeAnswer::Nothing;
                }
                let filing = filing_of(&owned, open.account);
                let Some(sync) = owned.core.account(open.account) else {
                    return OrganizeAnswer::Failed {
                        line: words::not_connected(),
                    };
                };
                let done = owned
                    .core
                    .call_for(open.account, async move {
                        sync.rename_label(&id, &wanted).await
                    })
                    .await;
                held_organize(&open).await;
                match done {
                    _ if open.closed.get() => OrganizeAnswer::Nothing,
                    Ok(()) => OrganizeAnswer::Done { line: None },
                    Err(err) => OrganizeAnswer::Failed {
                        line: with_reason(&filing.rename_failed(), &err, &[]),
                    },
                }
            })
        })
        .await
    }

    /// The question before label `id` goes.
    pub async fn delete_question(&self, id: String) -> Result<Option<QuestionData>, FfiError> {
        self.with(None, move |owned, open| {
            Box::pin(async move {
                let (labels, _) = labels_of(&owned, open.account).await;
                let label = labels.iter().find(|l| l.id == id)?;
                let provider = owned
                    .core
                    .read({
                        let account = open.account;
                        move |c| mailrs_store::accounts::account(c, account)
                    })
                    .await
                    .ok()
                    .flatten()
                    .map(|a| mailrs_discover::resolved_provider_name(a.provider_name()))
                    .unwrap_or_default();
                let question =
                    words::delete_question(filing_of(&owned, open.account), &label.name, &provider);
                Some(QuestionData {
                    heading: question.heading,
                    body: question.body,
                    verb: question.verb,
                    destructive: true,
                    token: 0,
                    remember: None,
                })
            })
        })
        .await
    }

    /// Deletes label `id`, once the person said yes.
    pub async fn delete(&self, id: String) -> Result<OrganizeAnswer, FfiError> {
        self.with(OrganizeAnswer::Nothing, move |owned, open| {
            Box::pin(async move {
                let (labels, _) = labels_of(&owned, open.account).await;
                let Some(label) = labels.iter().find(|l| l.id == id) else {
                    return OrganizeAnswer::Nothing;
                };
                let name = label.name.clone();
                let filing = filing_of(&owned, open.account);
                let Some(sync) = owned.core.account(open.account) else {
                    return OrganizeAnswer::Failed {
                        line: words::not_connected(),
                    };
                };
                let gone = id.clone();
                let done = owned
                    .core
                    .call_for(open.account, async move { sync.delete_label(&gone).await })
                    .await;
                held_organize(&open).await;
                match done {
                    _ if open.closed.get() => OrganizeAnswer::Nothing,
                    Ok(()) => OrganizeAnswer::Done {
                        line: Some(words::deleted_line(&name)),
                    },
                    Err(err) => OrganizeAnswer::Failed {
                        line: with_reason(&filing.delete_failed(), &err, &[]),
                    },
                }
            })
        })
        .await
    }

    /// Gives label `id` color `index` of Gmail's palette.
    pub async fn color(&self, id: String, index: u32) -> Result<OrganizeAnswer, FfiError> {
        self.with(OrganizeAnswer::Nothing, move |owned, open| {
            Box::pin(async move {
                let Some(color) = words::color(index as usize) else {
                    return OrganizeAnswer::Nothing;
                };
                let Some(sync) = owned.core.account(open.account) else {
                    return OrganizeAnswer::Failed {
                        line: words::not_connected(),
                    };
                };
                let done = owned
                    .core
                    .call_for(open.account, async move {
                        sync.set_label_color(&id, color).await
                    })
                    .await;
                held_organize(&open).await;
                match done {
                    _ if open.closed.get() => OrganizeAnswer::Nothing,
                    Ok(()) => OrganizeAnswer::Done { line: None },
                    Err(err) => OrganizeAnswer::Failed {
                        line: with_reason(
                            &gettext("Could not change the color: {reason}"),
                            &err,
                            &[],
                        ),
                    },
                }
            })
        })
        .await
    }

    /// Moves label `id` one place up or down among its siblings.
    pub async fn step(&self, id: String, up: bool) -> Result<OrganizeAnswer, FfiError> {
        self.with(OrganizeAnswer::Nothing, move |owned, open| {
            Box::pin(async move {
                let (labels, order) = labels_of(&owned, open.account).await;
                let rows = tree::label_rows(&labels, &order);
                let Some(placement) = tree::step(&rows, &id, if up { -1 } else { 1 }) else {
                    return OrganizeAnswer::Nothing;
                };
                place(&owned, &open, id, placement).await
            })
        })
        .await
    }

    /// Drops label `id` on label `on`: `before`, `inside` or after it.
    pub async fn drop_on(
        &self,
        id: String,
        on: String,
        zone: DropZone,
    ) -> Result<OrganizeAnswer, FfiError> {
        self.with(OrganizeAnswer::Nothing, move |owned, open| {
            Box::pin(async move {
                let (labels, order) = labels_of(&owned, open.account).await;
                let rows = tree::label_rows(&labels, &order);
                let filing = filing_of(&owned, open.account);
                match tree::place(&rows, &id, &on, zone.into()) {
                    Ok(Some(placement)) => place(&owned, &open, id, placement).await,
                    Ok(None) => OrganizeAnswer::Nothing,
                    Err(why) => OrganizeAnswer::Refused {
                        line: words::refusal(filing, &why),
                    },
                }
            })
        })
        .await
    }

    /// Closes the sheet: answers still on their way are dropped, and a
    /// change the server already has stays.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.organizing.borrow_mut().remove(&key) {
                open.closed.set(true);
            }
        });
    }
}

impl Drop for OrganizeHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// Which part of a row a dragged label is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DropZone {
    Before,
    Inside,
    After,
}

impl From<DropZone> for Zone {
    fn from(zone: DropZone) -> Zone {
        match zone {
            DropZone::Before => Zone::Before,
            DropZone::Inside => Zone::Inside,
            DropZone::After => Zone::After,
        }
    }
}

async fn place(
    owned: &Rc<Owned>,
    open: &OpenOrganize,
    id: String,
    placement: tree::Placement,
) -> OrganizeAnswer {
    let filing = filing_of(owned, open.account);
    let Some(sync) = owned.core.account(open.account) else {
        return OrganizeAnswer::Failed {
            line: words::not_connected(),
        };
    };
    let tree::Placement { name, order } = placement;
    let done = owned
        .core
        .call_for(open.account, async move {
            sync.place_label(&id, &name, &order).await
        })
        .await;
    held_organize(open).await;
    match done {
        _ if open.closed.get() => OrganizeAnswer::Nothing,
        Ok(()) => OrganizeAnswer::Done { line: None },
        Err(err) => OrganizeAnswer::Failed {
            line: with_reason(&filing.rename_failed(), &err, &[]),
        },
    }
}

impl ManageFoldersHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }
}

fn page(open: &OpenFolders, problem: Option<String>) -> FoldersPageData {
    let lines = subscriptions::lines(
        &open.folders.borrow(),
        &open.query.borrow(),
        &open.expanded.borrow(),
    );
    FoldersPageData {
        title: String::new(),
        explanation: gettext(
            "The sidebar shows the folders you subscribe to. Inbox and the folders mail is filed into always show.",
        ),
        search_placeholder: gettext("Search folders"),
        rows: lines.into_iter().map(row).collect(),
        problem,
        empty: gettext("No Matching Folders"),
    }
}

fn row(line: subscriptions::Line) -> FolderLineData {
    let (check, on) = match line.check {
        Check::Toggle(on) => (FolderCheckKind::Toggle, on),
        Check::AlwaysShown => (FolderCheckKind::AlwaysShown, true),
        Check::None => (FolderCheckKind::None, false),
    };
    let spoken = match check {
        FolderCheckKind::AlwaysShown => fill(
            &gettext("{folder}, always shown"),
            &[("folder", &line.path)],
        ),
        _ => line.path.clone(),
    };
    let arrow = match line.expanded {
        true => fill(
            &gettext("Hide the folders in {folder}"),
            &[("folder", &line.path)],
        ),
        false => fill(
            &gettext("Show the folders in {folder}"),
            &[("folder", &line.path)],
        ),
    };
    FolderLineData {
        id: line.id,
        path: line.path,
        name: line.label,
        depth: line.depth as u32,
        check,
        on,
        children: line.children,
        expanded: line.expanded,
        spoken,
        arrow,
    }
}

#[cfg(feature = "fake")]
async fn held_folders(open: &OpenFolders) {
    if let Some(hold) = &open.hold
        && let Some(wait) = hold.answering()
    {
        wait.await;
    }
}

#[cfg(not(feature = "fake"))]
async fn held_folders(_open: &OpenFolders) {}

#[uniffi::export]
impl ManageFoldersHandle {
    /// Reads the folders from the server. Nothing once the sheet closed.
    pub async fn load(&self) -> Result<Option<FoldersPageData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<FoldersPageData>> {
                    Box::pin(async move {
                        let open = owned.managing.borrow().get(&key).cloned()?;
                        let account = open.account;
                        let read = match owned.core.account(account) {
                            Some(sync) => {
                                owned
                                    .core
                                    .call_for(
                                        account,
                                        async move { sync.folder_subscriptions().await },
                                    )
                                    .await
                            }
                            None => {
                                Err(anyhow::anyhow!(gettext("This account is not syncing yet")))
                            }
                        };
                        held_folders(&open).await;
                        if open.closed.get() {
                            return None;
                        }
                        Some(match read {
                            Ok(folders) => {
                                *open.expanded.borrow_mut() = subscriptions::opened_for(&folders);
                                *open.folders.borrow_mut() = folders;
                                page(&open, None)
                            }
                            Err(err) => page(&open, Some(err.to_string())),
                        })
                    })
                },
            )
            .await
    }

    /// The rows a typed search leaves.
    pub async fn search(&self, text: String) -> Result<Option<FoldersPageData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<FoldersPageData>> {
                    Box::pin(async move {
                        let open = owned.managing.borrow().get(&key).cloned()?;
                        *open.query.borrow_mut() = text;
                        Some(page(&open, None))
                    })
                },
            )
            .await
    }

    /// Opens or closes the folder at `path`.
    pub async fn flip(&self, path: String) -> Result<Option<FoldersPageData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<FoldersPageData>> {
                    Box::pin(async move {
                        let open = owned.managing.borrow().get(&key).cloned()?;
                        {
                            let mut expanded = open.expanded.borrow_mut();
                            if !expanded.remove(&path) {
                                expanded.insert(path);
                            }
                        }
                        Some(page(&open, None))
                    })
                },
            )
            .await
    }

    /// Subscribes to the folder `id` or stops. The page it answers shows
    /// the box as the server settled it; the line says why a change was
    /// turned down.
    pub async fn set_subscribed(
        &self,
        id: String,
        on: bool,
    ) -> Result<Option<SubscriptionAnswer>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<SubscriptionAnswer>> {
                    Box::pin(async move {
                        let open = owned.managing.borrow().get(&key).cloned()?;
                        subscriptions::set(&mut open.folders.borrow_mut(), &id, on);
                        let Some(mut next) = open.sends.borrow_mut().want(&id, on) else {
                            // A request for this folder is out: it sends this one after.
                            return Some(SubscriptionAnswer {
                                page: page(&open, None),
                                line: None,
                            });
                        };
                        let mut line = None;
                        loop {
                            let done = match owned.core.account(open.account) {
                                Some(sync) => {
                                    let asked = id.clone();
                                    owned
                                        .core
                                        .call_for(open.account, async move {
                                            sync.set_folder_subscribed(&asked, next).await
                                        })
                                        .await
                                }
                                None => {
                                    Err(anyhow::anyhow!(gettext("This account is not syncing yet")))
                                }
                            };
                            held_folders(&open).await;
                            if open.closed.get() {
                                return None;
                            }
                            let server = match done {
                                Ok(()) => next,
                                Err(err) => {
                                    line = Some(fill(
                                        &gettext("Could not change the subscription: {reason}"),
                                        &[("reason", &err.to_string())],
                                    ));
                                    !next
                                }
                            };
                            let again = open.sends.borrow_mut().done(&id, server);
                            match again {
                                Some(more) => next = more,
                                None => {
                                    subscriptions::set(&mut open.folders.borrow_mut(), &id, server);
                                    break;
                                }
                            }
                        }
                        Some(SubscriptionAnswer {
                            page: page(&open, None),
                            line,
                        })
                    })
                },
            )
            .await
    }

    /// Closes the sheet: answers still on their way are dropped.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.managing.borrow_mut().remove(&key) {
                open.closed.set(true);
            }
        });
    }
}

impl Drop for ManageFoldersHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// How a subscription change came out.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SubscriptionAnswer {
    pub page: FoldersPageData,
    /// Why the server turned it down, when it did.
    pub line: Option<String>,
}
