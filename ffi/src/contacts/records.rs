//! What Contacts draws, as records for Swift: the sidebar, the list's rows
//! and the pages of the person, the two pages that decide something, the
//! page for someone seen in mail and the form. Each is the run's own
//! record with its words already said.

use mailrs_client::contacts::form::{self, Open, SectionKind, Shape};
use mailrs_client::contacts::lists::{AccountState, Row, RowKind, Sidebar};
use mailrs_client::contacts::page::{self, Icon, Link, PersonPage};
use mailrs_client::contacts::pairs::{self, FromPage, LinkPage, MergePage};
use mailrs_client::contacts::people;
use mailrs_client::contacts::run::{ListData, PageData};
use mailrs_client::format::{account_color_index, account_label};
use mailrs_domain::AccountId;

/// The picture beside a name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactFaceData {
    /// The whole path of the photo's file.
    pub file: Option<String>,
    pub initials: String,
    /// Which of the nine colors the initials sit on.
    pub hue: u32,
}

thread_local! {
    /// Where the photos of contacts are kept, which the owner's thread
    /// says each time it loads: a face names its photo by the whole path.
    static PHOTOS: std::cell::RefCell<std::path::PathBuf> = Default::default();
}

/// Says where the photos are kept, for the faces drawn on this thread.
pub(crate) fn set_photo_dir(dir: std::path::PathBuf) {
    PHOTOS.with(|p| *p.borrow_mut() = dir);
}

impl From<page::Face> for ContactFaceData {
    fn from(face: page::Face) -> Self {
        ContactFaceData {
            file: face
                .file
                .map(|f| PHOTOS.with(|p| p.borrow().join(f).to_string_lossy().into_owned())),
            initials: face.initials,
            hue: face.hue as u32,
        }
    }
}

/// An account's chip.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountChipData {
    pub account: i64,
    pub short: String,
    pub full: String,
    /// Which of the stylesheet's account colors.
    pub color: u32,
}

pub(crate) fn chip(account: AccountId) -> AccountChipData {
    let name = account_label(account);
    AccountChipData {
        account,
        short: name.short,
        full: name.full,
        color: account_color_index(account) as u32,
    }
}

fn chips(accounts: &[AccountId]) -> Vec<AccountChipData> {
    accounts.iter().map(|a| chip(*a)).collect()
}

/// A run of matching letters, in characters of the text it marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TextSpan {
    pub start: u32,
    pub len: u32,
}

fn spans(text: &str, query: &str) -> Vec<TextSpan> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    people::spans(text, query.trim())
        .into_iter()
        .map(|(start, len)| TextSpan {
            start: start as u32,
            len: len as u32,
        })
        .collect()
}

/// What a list row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ContactRowKind {
    Person,
    Merge,
    Pair,
    Mail,
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactRowData {
    pub id: String,
    pub name: String,
    pub sub: String,
    /// The letters of the name the search matched.
    pub spans: Vec<TextSpan>,
    /// The letters of the second line the search matched.
    pub sub_spans: Vec<TextSpan>,
    pub accounts: Vec<AccountChipData>,
    pub face: ContactFaceData,
    pub kind: ContactRowKind,
    /// Picked, while Select is on.
    pub checked: bool,
}

fn row(row: Row, query: &str) -> ContactRowData {
    ContactRowData {
        spans: spans(&row.name, query),
        sub_spans: spans(&row.sub, query),
        accounts: chips(&row.accounts),
        face: page::Face::of(&row.name, row.photo).into(),
        kind: match row.kind {
            RowKind::Person(_) => ContactRowKind::Person,
            RowKind::Merge(_) => ContactRowKind::Merge,
            RowKind::Pair(_) => ContactRowKind::Pair,
            RowKind::Mail(_) => ContactRowKind::Mail,
        },
        id: row.id,
        name: row.name,
        sub: row.sub,
        checked: row.checked,
    }
}

/// Words in place of the rows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactStatusData {
    pub title: String,
    pub text: String,
    /// The account a Turn On button turns contacts on for.
    pub turn_on: Option<i64>,
}

/// The list column.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactListData {
    pub title: String,
    pub sub: String,
    pub status: Option<ContactStatusData>,
    pub rows: Vec<ContactRowData>,
    /// The list on screen: the id `show_list` takes.
    pub list_id: String,
    pub selected: Option<String>,
    /// How many rows are picked, while Select is on.
    pub picked: Option<u32>,
    pub placeholder: String,
    pub search_visible: bool,
    /// The account whose list this is, when its menu offers Turn Off.
    pub turn_off: Option<i64>,
    pub query: String,
}

impl From<ListData> for ContactListData {
    fn from(list: ListData) -> Self {
        let query = list.query;
        ContactListData {
            list_id: list.list_id,
            title: list.heading.title,
            sub: list.heading.sub,
            status: list.status.map(|s| ContactStatusData {
                title: s.title,
                text: s.text,
                turn_on: s.turn_on,
            }),
            rows: list.rows.into_iter().map(|r| row(r, &query)).collect(),
            selected: list.selected,
            picked: list.picked.map(|n| n as u32),
            placeholder: list.placeholder,
            search_visible: list.search_visible,
            turn_off: list.turn_off,
            query,
        }
    }
}

/// One of the sidebar's lists.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactListLineData {
    /// The id `show_list` takes.
    pub id: String,
    pub title: String,
    pub count: u32,
    pub tip: String,
}

/// A group of contacts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactGroupLineData {
    pub id: String,
    pub title: String,
    pub count: u32,
}

/// How an account's contacts stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ContactAccountState {
    Off,
    Empty,
    Holding,
}

/// An account's row in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactAccountLineData {
    pub id: String,
    pub account: i64,
    pub chip: AccountChipData,
    pub email: String,
    pub state: ContactAccountState,
    /// "Off", "On" or none: what the row says beside the name.
    pub word: Option<String>,
    pub spoken: String,
    pub can_turn_off: bool,
}

/// The sidebar: the lists, the groups, the accounts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactsSidebarData {
    pub lists: Vec<ContactListLineData>,
    pub groups: Vec<ContactGroupLineData>,
    pub accounts: Vec<ContactAccountLineData>,
}

impl From<Sidebar> for ContactsSidebarData {
    fn from(sidebar: Sidebar) -> Self {
        ContactsSidebarData {
            lists: sidebar
                .lists
                .into_iter()
                .map(|l| ContactListLineData {
                    id: l.list.id(),
                    title: l.title,
                    count: l.count as u32,
                    tip: l.tip,
                })
                .collect(),
            groups: sidebar
                .groups
                .into_iter()
                .map(|g| ContactGroupLineData {
                    id: g.list.id(),
                    title: g.title,
                    count: g.count as u32,
                })
                .collect(),
            accounts: sidebar
                .accounts
                .into_iter()
                .map(|a| ContactAccountLineData {
                    id: a.list.id(),
                    account: a.id,
                    chip: chip(a.id),
                    email: a.email,
                    state: match a.state {
                        AccountState::Off => ContactAccountState::Off,
                        AccountState::Empty => ContactAccountState::Empty,
                        AccountState::Holding => ContactAccountState::Holding,
                    },
                    word: a.word,
                    spoken: a.spoken,
                    can_turn_off: a.can_turn_off,
                })
                .collect(),
        }
    }
}

/// The icon a line wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ContactIconKind {
    Building,
    Mail,
    Phone,
    Globe,
    Pin,
    Cake,
    Star,
    Note,
    Tag,
    Chat,
    Key,
    Image,
}

impl From<Icon> for ContactIconKind {
    fn from(icon: Icon) -> Self {
        match icon {
            Icon::Building => ContactIconKind::Building,
            Icon::Mail => ContactIconKind::Mail,
            Icon::Phone => ContactIconKind::Phone,
            Icon::Globe => ContactIconKind::Globe,
            Icon::Pin => ContactIconKind::Pin,
            Icon::Cake => ContactIconKind::Cake,
            Icon::Star => ContactIconKind::Star,
            Icon::Note => ContactIconKind::Note,
            Icon::Tag => ContactIconKind::Tag,
            Icon::Chat => ContactIconKind::Chat,
            Icon::Key => ContactIconKind::Key,
            Icon::Image => ContactIconKind::Image,
        }
    }
}

/// Where a line goes when pressed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ContactLinkData {
    /// Opens a web address.
    Web { uri: String },
    /// Starts a message to this address.
    Write { email: String },
    /// Opens a conversation in Mail.
    Thread { account: i64, thread: String },
    /// Searches mail for these addresses.
    Search { emails: Vec<String> },
}

impl From<Link> for ContactLinkData {
    fn from(link: Link) -> Self {
        match link {
            Link::Web(uri) => ContactLinkData::Web { uri },
            Link::Write(email) => ContactLinkData::Write { email },
            Link::Thread { account, thread } => ContactLinkData::Thread { account, thread },
            Link::Search(emails) => ContactLinkData::Search { emails },
        }
    }
}

/// A phone action the Mac shows when it has an app for its link.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactPhoneActionData {
    pub menu_item: Option<String>,
    pub uri: String,
    pub label: String,
    pub failure: String,
}

/// One line of a page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactLineData {
    pub icon: ContactIconKind,
    pub text: String,
    pub sub: String,
    pub tip: Option<String>,
    pub link: Option<ContactLinkData>,
    pub phone_actions: Vec<ContactPhoneActionData>,
}

impl From<page::Line> for ContactLineData {
    fn from(line: page::Line) -> Self {
        ContactLineData {
            phone_actions: line
                .phone_actions()
                .into_iter()
                .flatten()
                .map(|action| ContactPhoneActionData {
                    menu_item: action.menu_item,
                    uri: action.uri,
                    label: action.label,
                    failure: action.failure,
                })
                .collect(),
            icon: line.icon.into(),
            text: line.text,
            sub: line.sub,
            tip: line.tip,
            link: line.link.map(Into::into),
        }
    }
}

fn lines(lines: Vec<page::Line>) -> Vec<ContactLineData> {
    lines.into_iter().map(Into::into).collect()
}

/// A titled group of lines.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactSectionData {
    pub title: String,
    pub lines: Vec<ContactLineData>,
}

/// A contact's place in the account that holds it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactKeyData {
    pub account: i64,
    pub resource: String,
}

/// The VIP button.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactVipData {
    pub on: bool,
    pub title: String,
    pub tip: String,
}

/// The buttons under the name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactActionsData {
    pub vip: ContactVipData,
    /// The contact Edit changes, none when the person is read only.
    pub edit: Option<ContactKeyData>,
    /// New Message: the account to write from.
    pub write_from: i64,
    pub write_to: String,
    /// All Their Mail: the addresses to search for.
    pub all_mail: Vec<String>,
}

/// The remote images switch.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactSwitchData {
    pub icon: ContactIconKind,
    pub title: String,
    pub sub: String,
    pub spoken: String,
    pub on: bool,
}

/// What the page says about this computer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactLocalData {
    pub title: String,
    pub key: ContactLineData,
    pub images: ContactSwitchData,
}

/// A person's page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PersonPageData {
    pub name: String,
    pub email: String,
    pub accounts: Vec<AccountChipData>,
    pub face: ContactFaceData,
    pub actions: ContactActionsData,
    pub hint: Option<String>,
    pub sections: Vec<ContactSectionData>,
    /// The mail and key lines arrive after the page; the page is sent
    /// again with them.
    pub mail_pending: bool,
    pub key_pending: bool,
    pub local: ContactLocalData,
}

fn person(page: PersonPage) -> PersonPageData {
    PersonPageData {
        accounts: chips(&page.accounts),
        face: page.face.into(),
        actions: ContactActionsData {
            vip: ContactVipData {
                on: page.actions.vip.on,
                title: page.actions.vip.title,
                tip: page.actions.vip.tip,
            },
            edit: page
                .actions
                .edit
                .map(|(account, resource)| ContactKeyData { account, resource }),
            write_from: page.actions.new_message.0,
            write_to: page.actions.new_message.1,
            all_mail: page.actions.all_mail,
        },
        hint: page.hint,
        sections: page
            .sections
            .into_iter()
            .map(|s| ContactSectionData {
                title: s.title,
                lines: lines(s.lines),
            })
            .collect(),
        mail_pending: page.mail_pending,
        key_pending: page.key_pending,
        local: ContactLocalData {
            title: page.local.title,
            key: page.local.key.into(),
            images: ContactSwitchData {
                icon: page.local.images.icon.into(),
                title: page.local.images.title,
                sub: page.local.images.sub,
                spoken: page.local.images.spoken,
                on: page.local.images.on,
            },
        },
        name: page.name,
        email: page.email,
    }
}

/// One of two contacts a radio button picks.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactChoiceData {
    pub index: u32,
    pub name: String,
    pub sub: String,
    pub on: bool,
}

fn choices(choices: Vec<pairs::Choice>) -> Vec<ContactChoiceData> {
    choices
        .into_iter()
        .map(|c| ContactChoiceData {
            index: c.index as u32,
            name: c.name,
            sub: c.sub,
            on: c.on,
        })
        .collect()
}

/// What the contact that stays says about itself.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactCardData {
    pub title: String,
    pub name: String,
    pub sub: Option<String>,
    pub accounts: Vec<AccountChipData>,
    pub face: ContactFaceData,
    pub lines: Vec<ContactLineData>,
}

fn card(card: pairs::Card) -> ContactCardData {
    ContactCardData {
        accounts: chips(&card.accounts),
        face: card.face.into(),
        lines: lines(card.lines),
        title: card.title,
        name: card.name,
        sub: card.sub,
    }
}

/// The page that merges two contacts of one account.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MergePageData {
    pub heading: String,
    pub intro: String,
    pub which_title: String,
    /// `index` is the contact's number in the book, which `keep_contact`
    /// takes back.
    pub which: Vec<ContactChoiceData>,
    pub delete: String,
    pub keeps: ContactCardData,
    /// What the kept contact takes from the other, or none.
    pub added: Option<ContactMovedData>,
    /// What the other holds and the kept one does not take, or none.
    pub left_out: Option<ContactMovedData>,
}

/// Some of what one contact of a merge holds.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactMovedData {
    pub title: String,
    pub lines: Vec<ContactMovedLineData>,
}

/// One thing that moves in a merge, or stays behind: the value over its
/// label.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactMovedLineData {
    pub value: String,
    pub label: String,
}

fn moved(moved: pairs::Moved) -> ContactMovedData {
    ContactMovedData {
        title: moved.title,
        lines: moved
            .lines
            .into_iter()
            .map(|(value, label)| ContactMovedLineData { value, label })
            .collect(),
    }
}

fn merge(page: MergePage) -> MergePageData {
    MergePageData {
        heading: page.heading,
        intro: page.intro,
        which_title: page.which_title,
        which: choices(page.which),
        delete: page.delete,
        keeps: card(page.keeps),
        added: page.added.map(moved),
        left_out: page.left_out.map(moved),
    }
}

/// The page that links the same person in two accounts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkPageData {
    pub heading: String,
    pub intro: String,
    pub two_title: String,
    pub two: Vec<ContactChoiceData>,
    pub name_title: String,
    /// `index` 0 is the first contact's name.
    pub names: Vec<ContactChoiceData>,
    pub shows: ContactCardData,
    pub link: String,
}

fn link(page: LinkPage) -> LinkPageData {
    LinkPageData {
        heading: page.heading,
        intro: page.intro,
        two_title: page.two_title,
        two: choices(page.two),
        name_title: page.name_title,
        names: choices(page.names),
        shows: card(page.shows),
        link: page.link,
    }
}

/// The page for someone the mailbox has seen who is not a contact.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FromPageData {
    pub name: String,
    pub sub: String,
    pub face: ContactFaceData,
    pub all_mail: Vec<String>,
    pub save: String,
    /// The accounts a contact can be saved to.
    pub targets: Vec<AccountChipData>,
    pub save_to: String,
    pub no_targets: Option<String>,
    pub hint: String,
    pub latest_title: Option<String>,
    pub latest: Option<ContactLineData>,
    pub mail_pending: bool,
    pub address_title: String,
    pub address: ContactLineData,
}

fn from_mail(page: FromPage) -> FromPageData {
    let (latest_title, latest) = match page.latest {
        Some((title, line)) => (Some(title), Some(line.into())),
        None => (None, None),
    };
    FromPageData {
        face: page.face.into(),
        targets: page.targets.iter().map(|(id, _)| chip(*id)).collect(),
        address: page.address.into(),
        name: page.name,
        sub: page.sub,
        all_mail: page.all_mail,
        save: page.save,
        save_to: page.save_to,
        no_targets: page.no_targets,
        hint: page.hint,
        latest_title,
        latest,
        mail_pending: page.mail_pending,
        address_title: page.address_title,
    }
}

/// One typed field: a label and a value.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactFieldData {
    pub label: String,
    pub value: String,
}

/// What the form holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct ContactValuesData {
    pub name: String,
    pub organization: String,
    pub emails: Vec<String>,
    pub phones: Vec<String>,
    pub birthday: String,
    pub notes: String,
    /// Seven parts to an address, in the order of the section's labels.
    pub addresses: Vec<Vec<String>>,
    pub urls: Vec<String>,
    pub groups: Vec<String>,
    pub dates: Vec<ContactFieldData>,
    pub custom: Vec<ContactFieldData>,
}

fn fields(fields: Vec<mailrs_domain::contact::Field>) -> Vec<ContactFieldData> {
    fields
        .into_iter()
        .map(|f| ContactFieldData {
            label: f.label,
            value: f.value,
        })
        .collect()
}

impl From<form::Values> for ContactValuesData {
    fn from(v: form::Values) -> Self {
        ContactValuesData {
            name: v.name,
            organization: v.organization,
            emails: v.emails,
            phones: v.phones,
            birthday: v.birthday,
            notes: v.notes,
            addresses: v.addresses.into_iter().map(|a| a.to_vec()).collect(),
            urls: v.urls,
            groups: v.groups,
            dates: fields(v.dates),
            custom: fields(v.custom),
        }
    }
}

/// How one row of a section is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FormShapeKind {
    Plain,
    Labeled,
    Address,
}

/// Which list of the values a section holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FormSectionKind {
    Emails,
    Phones,
    Addresses,
    Urls,
    Groups,
    Dates,
    Custom,
}

/// One list of rows in the form.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormSectionData {
    pub kind: FormSectionKind,
    pub shape: FormShapeKind,
    pub title: Option<String>,
    pub add: String,
    pub labels: Vec<String>,
    pub first: Option<String>,
    pub rows: Vec<Vec<String>>,
    pub at_least: u32,
}

/// The form, opened.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactFormData {
    pub new: bool,
    pub title: String,
    pub targets: Vec<AccountChipData>,
    pub chosen: u32,
    /// The contacts of the person that can be edited, one per account.
    pub others: Vec<ContactKeyData>,
    pub hint: String,
    pub values: ContactValuesData,
    pub sections: Vec<FormSectionData>,
    pub has_photo: bool,
    pub no_targets: Option<String>,
    /// The contact being edited.
    pub editing: Option<ContactKeyData>,
    /// "Delete Ada from Work", none for a new contact or a read only one.
    pub delete: Option<String>,
}

fn form_data(open: Open) -> ContactFormData {
    ContactFormData {
        new: open.new,
        title: open.title,
        targets: chips(&open.targets),
        chosen: open.chosen as u32,
        others: open
            .others
            .iter()
            .map(|c| ContactKeyData {
                account: c.account_id,
                resource: c.resource.clone(),
            })
            .collect(),
        hint: open.hint,
        values: open.values.into(),
        sections: open
            .sections
            .into_iter()
            .map(|s| FormSectionData {
                kind: match s.kind {
                    SectionKind::Emails => FormSectionKind::Emails,
                    SectionKind::Phones => FormSectionKind::Phones,
                    SectionKind::Addresses => FormSectionKind::Addresses,
                    SectionKind::Urls => FormSectionKind::Urls,
                    SectionKind::Groups => FormSectionKind::Groups,
                    SectionKind::Dates => FormSectionKind::Dates,
                    SectionKind::Custom => FormSectionKind::Custom,
                },
                shape: match s.shape {
                    Shape::Plain => FormShapeKind::Plain,
                    Shape::Labeled => FormShapeKind::Labeled,
                    Shape::Address => FormShapeKind::Address,
                },
                title: s.title,
                add: s.add,
                labels: s.labels,
                first: s.first,
                rows: s.rows,
                at_least: s.at_least as u32,
            })
            .collect(),
        has_photo: open.has_photo,
        no_targets: open.no_targets,
        delete: open.original.as_ref().and_then(form::delete_line),
        editing: open.original.map(|c| ContactKeyData {
            account: c.account_id,
            resource: c.resource,
        }),
    }
}

/// What the page column shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ContactPageData {
    Person {
        page: PersonPageData,
    },
    Merge {
        page: MergePageData,
    },
    Link {
        page: LinkPageData,
    },
    From {
        page: FromPageData,
    },
    Form {
        form: ContactFormData,
    },
    /// Nothing is selected. With `list_only` the page column goes and the
    /// list takes the width.
    Empty {
        list_only: bool,
    },
}

impl From<PageData> for ContactPageData {
    fn from(page: PageData) -> Self {
        match page {
            PageData::View(p) => ContactPageData::Person { page: person(*p) },
            PageData::Merge(p) => ContactPageData::Merge { page: merge(*p) },
            PageData::Link(p) => ContactPageData::Link { page: link(*p) },
            PageData::From(p) => ContactPageData::From {
                page: from_mail(*p),
            },
            PageData::Form(o) => ContactPageData::Form {
                form: form_data(*o),
            },
            PageData::Empty { list_only } => ContactPageData::Empty { list_only },
        }
    }
}

/// The Undo lane under the window.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactLaneData {
    pub words: String,
    pub undo: bool,
    /// Which lane this is: `lane_ended` takes it back after `seconds`.
    pub token: u64,
    pub seconds: u32,
}

/// A question the window asks before it goes on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactsQuestionData {
    pub heading: String,
    pub body: String,
    pub keep: String,
    pub discard: String,
}

/// A question with two answers: Turn Off Contacts asks one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactAskData {
    pub heading: String,
    pub body: String,
    pub cancel: String,
    pub ok: String,
}

impl From<mailrs_client::contacts::lists::Asking> for ContactAskData {
    fn from(a: mailrs_client::contacts::lists::Asking) -> Self {
        ContactAskData {
            heading: a.heading,
            body: a.body,
            cancel: a.cancel,
            ok: a.ok,
        }
    }
}

/// The words while several rows are selected.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactManyData {
    pub title: String,
    pub delete: String,
}

/// What a save does to the photo.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PhotoChangeData {
    /// The photo stays as it is.
    Keep,
    /// The photo goes.
    Remove,
    /// The photo is this square picture, as PNG.
    Replace { png: Vec<u8> },
}

impl From<PhotoChangeData> for form::PhotoChange {
    fn from(change: PhotoChangeData) -> Self {
        match change {
            PhotoChangeData::Keep => form::PhotoChange::Keep,
            PhotoChangeData::Remove => form::PhotoChange::Remove,
            PhotoChangeData::Replace { png } => form::PhotoChange::Replace(png),
        }
    }
}

/// What a form's Save came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SaveOutcome {
    /// Saved, or nothing to save: the form closed.
    Saved,
    /// Not saved: Rust's words say why, and the form stays.
    Said { words: String },
}

/// The square a crop keeps, in pixels of the picture from its top left,
/// and the side the kept square is scaled to.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SquareData {
    pub left: f64,
    pub top: f64,
    pub side: f64,
    pub face: u32,
}

impl From<ContactValuesData> for form::Values {
    fn from(v: ContactValuesData) -> Self {
        let field = |f: ContactFieldData| mailrs_domain::contact::Field {
            label: f.label,
            value: f.value,
        };
        form::Values {
            name: v.name,
            organization: v.organization,
            emails: v.emails,
            phones: v.phones,
            birthday: v.birthday,
            notes: v.notes,
            // Seven parts to an address: a short row is padded, a long
            // one cut.
            addresses: v
                .addresses
                .into_iter()
                .map(|a| {
                    let mut parts: [String; 7] = Default::default();
                    for (part, text) in parts.iter_mut().zip(a) {
                        *part = text;
                    }
                    parts
                })
                .collect(),
            urls: v.urls,
            groups: v.groups,
            dates: v.dates.into_iter().map(field).collect(),
            custom: v.custom.into_iter().map(field).collect(),
        }
    }
}

/// What a photo that cannot be opened says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhotoRefusalData {
    pub heading: String,
    pub body: String,
    pub close: String,
}

/// One address on a sender's card.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SenderAddressData {
    pub address: String,
    /// "Email" for the one to write to, "Other email" for the rest.
    pub sub: String,
}

/// Who a sender's card is about, from the address book or the header.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SenderContactData {
    pub name: String,
    /// The address to write to.
    pub email: String,
    pub addresses: Vec<SenderAddressData>,
    pub organization: Option<String>,
    pub phone: Option<String>,
    pub face: ContactFaceData,
    pub vip: ContactVipData,
    /// The search for everything this person sent.
    pub all_mail: String,
    /// The contact in the address book, none for a stranger.
    pub found: Option<ContactKeyData>,
}

impl SenderContactData {
    /// The card as Swift draws it. A photo is a file name under `photos`.
    pub(crate) fn of(card: mailrs_client::contacts::card::Card, photos: &std::path::Path) -> Self {
        SenderContactData {
            name: card.name,
            email: card.email,
            addresses: card
                .addresses
                .into_iter()
                .map(|a| SenderAddressData {
                    address: a.address,
                    sub: a.sub,
                })
                .collect(),
            organization: card.organization,
            phone: card.phone,
            face: ContactFaceData {
                file: card
                    .face
                    .file
                    .map(|f| photos.join(f).to_string_lossy().into_owned()),
                initials: card.face.initials,
                hue: card.face.hue as u32,
            },
            vip: ContactVipData {
                on: card.vip.on,
                title: card.vip.title,
                tip: card.vip.tip,
            },
            all_mail: card.all_mail,
            found: card
                .found
                .map(|(account, resource)| ContactKeyData { account, resource }),
        }
    }
}
