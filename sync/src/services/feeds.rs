//! Calendars subscribed to by link, behind the calendar service the local
//! copy reads. Each subscription is one calendar on the holder account
//! ([`mailrs_domain::Provider::Feeds`]) and one link in the store. A read
//! fetches the link when it is due, and gives the copy the whole feed:
//! the copy stores its events as any calendar's, and what the feed no
//! longer lists goes. The feed is read only, so every write is refused.

use std::collections::HashSet;
use std::sync::Arc;

use mailrs_dav::DavError;
use mailrs_dav::feed::{Answer, Fetcher, Validators};
use mailrs_dav::ical;
use mailrs_domain::calendar::list::ListEdit;
use mailrs_domain::calendar::{self as model};
use mailrs_domain::invitation::Answer as Reply;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::{Db, feeds};

use super::CalendarService;
use crate::BackendError;

/// How long a feed waits between reads unless it asks for more.
pub const READ_EVERY: i64 = 6 * 60 * 60;
/// The shortest a feed may ask to wait, and still be heard: a feed that
/// asks for less is read as often as any other.
const SHORTEST: i64 = 60 * 60;
/// The longest the app waits, whatever a feed asks.
const LONGEST: i64 = 7 * 24 * 60 * 60;
/// How long after a failed read the next one comes.
const RETRY_AFTER: i64 = 10 * 60;
/// The token a read leaves, so the next one is a read of changes.
const TOKEN: &str = "feed";

#[derive(Clone)]
pub struct Feeds {
    db: Db,
    account_id: AccountId,
    fetcher: Arc<Fetcher>,
}

impl Feeds {
    pub fn new(db: Db, account_id: AccountId) -> Feeds {
        Feeds::with_fetcher(db, account_id, Fetcher::system())
    }

    /// Reads through `fetcher`, which tests give a lookup of their own.
    pub fn with_fetcher(db: Db, account_id: AccountId, fetcher: Fetcher) -> Feeds {
        Feeds {
            db,
            account_id,
            fetcher: Arc::new(fetcher),
        }
    }
}

fn stored(err: mailrs_store::StoreError) -> BackendError {
    BackendError::Refused(err.to_string())
}

fn read_only() -> BackendError {
    BackendError::Refused(gettext("A calendar you subscribe to can only be read."))
}

/// Why a read failed, for the line the sidebar shows beside the calendar.
fn reason(err: &DavError) -> String {
    match err {
        DavError::Forbidden(_) => gettext("This link leads to this computer or the local network."),
        DavError::Http { status, .. } => fill(
            &gettext("The server answered with the error {status}."),
            &[("status", &status.to_string())],
        ),
        DavError::Busy(_) => gettext("The server is busy. Penguin Mail will try again later."),
        DavError::TooLarge(_) => gettext("The calendar is too large to read."),
        DavError::Parse(_) => gettext("The link does not hold a calendar."),
        DavError::Invalid(_) => gettext("This is not a calendar link."),
        _ => gettext("Penguin Mail could not reach the server."),
    }
}

impl CalendarService for Feeds {
    async fn calendars(&self) -> Result<Vec<model::Calendar>, BackendError> {
        let account_id = self.account_id;
        self.db
            .read(move |c| mailrs_store::calendar::calendars(c, account_id))
            .await
            .map_err(stored)
    }

    async fn event_changes(
        &self,
        calendar: &str,
        token: Option<&str>,
        page: Option<&str>,
        _from: EpochMillis,
    ) -> Result<model::EventPage, BackendError> {
        let account_id = self.account_id;
        let unchanged = || model::EventPage {
            next_sync: token.map(str::to_string),
            ..model::EventPage::default()
        };
        if page.is_some() {
            return Ok(unchanged());
        }
        let id = calendar.to_string();
        let feed = self
            .db
            .read(move |c| feeds::get(c, account_id, &id))
            .await
            .map_err(stored)?
            .ok_or(BackendError::NotFound)?;
        let now = crate::now_millis();
        let wait = match feed.error {
            Some(_) => RETRY_AFTER,
            None => feed.interval.unwrap_or(READ_EVERY),
        };
        let due = feed.fetched_at.is_none_or(|at| now - at >= wait * 1000);
        // A read of the whole calendar has no validators to send: the
        // answer must hold every event, not say nothing changed. One that
        // failed still waits out its retry, but a calendar read fine and
        // without a token (its copy was emptied) is read again at once.
        if !due && (token.is_some() || feed.error.is_some()) {
            return match token {
                Some(_) => Ok(unchanged()),
                None => Err(BackendError::Offline(feed.error.unwrap_or_default())),
            };
        }
        let seen = match token {
            Some(_) => Validators {
                etag: feed.etag.clone(),
                last_modified: feed.last_modified.clone(),
            },
            None => Validators::default(),
        };
        let read = match self.fetcher.fetch(&feed.url, &seen).await {
            Ok(Answer::Unchanged) => {
                let (id, seen) = (calendar.to_string(), seen);
                self.db
                    .write(move |c| {
                        feeds::fetched(
                            c,
                            account_id,
                            &id,
                            now,
                            &feeds::Fetched {
                                etag: seen.etag.as_deref(),
                                last_modified: seen.last_modified.as_deref(),
                                interval: feed.interval.unwrap_or(READ_EVERY),
                                name: None,
                                zone: None,
                            },
                        )
                    })
                    .await
                    .map_err(stored)?;
                return Ok(unchanged());
            }
            Ok(Answer::Body { text, validators }) => ical::read_feed(&text, calendar)
                .map(|read| (read, validators))
                .map_err(|err| (err, calendar.to_string())),
            Err(err) => Err((err, calendar.to_string())),
        };
        let (read, validators) = match read {
            Ok(read) => read,
            // The events it has stay; the sidebar says the read failed.
            Err((err, id)) => {
                tracing::info!(account = account_id, calendar = id, %err, "could not read a calendar link");
                let why = reason(&err);
                let failure = err.to_string();
                self.db
                    .write(move |c| feeds::failed(c, account_id, &id, now, &why))
                    .await
                    .map_err(stored)?;
                // A whole read that failed is no empty calendar: an empty
                // page would let the copy sweep every event.
                return match token {
                    Some(_) => Ok(unchanged()),
                    None => Err(BackendError::Offline(failure)),
                };
            }
        };
        let interval = read
            .refresh
            .filter(|&asked| asked > SHORTEST)
            .map_or(READ_EVERY, |asked| asked.min(LONGEST));
        let id = calendar.to_string();
        let kept: HashSet<&str> = read.events.iter().map(|e| e.id.as_str()).collect();
        let held = {
            let id = id.clone();
            self.db
                .read(move |c| feeds::event_ids(c, account_id, &id))
                .await
                .map_err(stored)?
        };
        let removed = held
            .into_iter()
            .filter(|held| !kept.contains(held.as_str()))
            .collect();
        {
            let (id, name, zone) = (id, read.name.clone(), read.zone.clone());
            self.db
                .write(move |c| {
                    feeds::fetched(
                        c,
                        account_id,
                        &id,
                        now,
                        &feeds::Fetched {
                            etag: validators.etag.as_deref(),
                            last_modified: validators.last_modified.as_deref(),
                            interval,
                            name: name.as_deref(),
                            zone: zone.as_deref(),
                        },
                    )
                })
                .await
                .map_err(stored)?;
        }
        Ok(model::EventPage {
            events: read.events,
            removed,
            next_page: None,
            next_sync: Some(TOKEN.to_string()),
            whole_series: read.series,
        })
    }

    /// A feed is stored whole, so there is no older range to fetch.
    async fn event_range(
        &self,
        _calendar: &str,
        _from: EpochMillis,
        _to: EpochMillis,
        _page: Option<&str>,
    ) -> Result<model::EventPage, BackendError> {
        Ok(model::EventPage::default())
    }

    async fn put_event(
        &self,
        _event: &model::Event,
        _etag: Option<&str>,
        _create: bool,
        _notify: model::Notify,
    ) -> Result<model::Event, BackendError> {
        Err(read_only())
    }

    async fn remove_event(
        &self,
        _calendar: &str,
        _id: &str,
        _etag: Option<&str>,
        _notify: model::Notify,
    ) -> Result<(), BackendError> {
        Err(read_only())
    }

    async fn import_event(&self, _event: &model::Event) -> Result<model::Event, BackendError> {
        Err(read_only())
    }

    async fn upload_attachment(
        &self,
        _file: &model::Attachment,
        _sent: Arc<std::sync::atomic::AtomicU64>,
    ) -> Result<model::Attachment, BackendError> {
        Err(read_only())
    }

    async fn share_file(&self, _file_id: &str, _email: &str) -> Result<(), BackendError> {
        Err(read_only())
    }

    async fn delete_file(&self, _file_id: &str) -> Result<(), BackendError> {
        Err(BackendError::Unsupported)
    }

    async fn move_event(
        &self,
        _event: &model::Event,
        _destination: &str,
        _notify: model::Notify,
    ) -> Result<model::Event, BackendError> {
        Err(read_only())
    }

    async fn answer_event(
        &self,
        _calendar: &str,
        _id: &str,
        _me: &str,
        _answer: Reply,
        _note: Option<&str>,
    ) -> Result<model::Event, BackendError> {
        Err(read_only())
    }

    /// The list edits a subscription takes happen on this computer
    /// already, so there is nothing to send.
    async fn edit_list(
        &self,
        calendar: &str,
        edit: &ListEdit,
    ) -> Result<Option<model::Calendar>, BackendError> {
        match edit {
            // A name the person chose is kept over the feed's own.
            ListEdit::Rename { .. } => {
                let (account_id, id) = (self.account_id, calendar.to_string());
                self.db
                    .write(move |c| feeds::keep_name(c, account_id, &id))
                    .await
                    .map_err(stored)?;
                Ok(None)
            }
            ListEdit::Recolor { .. } | ListEdit::Hide { .. } | ListEdit::Unsubscribe => Ok(None),
            _ => Err(BackendError::Unsupported),
        }
    }
}
