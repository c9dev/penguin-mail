//! The neutral query tree as IMAP SEARCH keys (RFC 3501 section 6.4.4).
//! IMAP searches one mailbox at a time and has no key for an attachment
//! or a category, so a query naming one cannot be said, and the caller
//! answers it from the store alone.

use chrono::NaiveDate;
use mailrs_domain::query::{Query, Term, plain};
use mailrs_domain::{Location, MailSet, Role};
use std::collections::{HashSet, VecDeque};

use super::keywords::flag_of;
use super::mailboxes::display_name;
use super::syntax::{imap_date, string};
use super::{Imap, ImapApi, Submit, window};
use crate::BackendError;
use crate::services::{Backfill, MailBackend, RemoteRef, SearchQuery};

/// A query IMAP has no words for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unsayable;

/// The one mailbox a query's top level says to search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    /// A role mailbox, or one mailbox by the server's id.
    Set(MailSet),
    /// A mailbox by the name a person typed, as a smart mailbox's label
    /// condition holds it.
    Named(String),
}

/// A query as SEARCH keys, and the mailbox its top level names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Printed {
    pub within: Option<Place>,
    pub keys: String,
}

/// `query` as SEARCH keys on `today`, the day `NewerThan` counts back
/// from. A mailbox named at the top level becomes the place searched;
/// anywhere deeper it cannot be said, since one SEARCH looks in one
/// mailbox.
pub(super) fn print(query: &Query, today: NaiveDate) -> Result<Printed, Unsayable> {
    let parts: Vec<&Query> = match query {
        Query::And(all) => all.iter().collect(),
        other => vec![other],
    };
    let mut within = None;
    let mut keys = Vec::new();
    for part in parts {
        let place = match part {
            Query::Term(Term::In(set @ (MailSet::Role(_) | MailSet::Mailbox(_)))) => {
                Some(Place::Set(set.clone()))
            }
            Query::Term(Term::MailboxNamed(name)) => Some(Place::Named(plain(name))),
            _ => None,
        };
        match place {
            Some(place) => {
                if within.replace(place).is_some() {
                    return Err(Unsayable);
                }
            }
            None => keys.extend(key(part, today)?),
        }
    }
    let keys = match keys.is_empty() {
        true => "ALL".to_string(),
        false => keys.join(" "),
    };
    Ok(Printed { within, keys })
}

fn print_parts(query: &Query, today: NaiveDate) -> Result<Vec<Printed>, Unsayable> {
    match print(query, today) {
        Ok(one) => Ok(vec![one]),
        Err(_) => match query {
            Query::Or(parts) => {
                let mut printed = Vec::new();
                for part in parts {
                    printed.extend(print_parts(part, today)?);
                }
                Ok(printed)
            }
            Query::And(parts) => {
                let Some((at, choices)) =
                    parts.iter().enumerate().find_map(|(at, part)| match part {
                        Query::Or(choices) => Some((at, choices)),
                        _ => None,
                    })
                else {
                    return Err(Unsayable);
                };
                let mut printed = Vec::new();
                for choice in choices {
                    let mut branch = parts.clone();
                    branch[at] = choice.clone();
                    printed.extend(print_parts(&Query::And(branch), today)?);
                }
                Ok(printed)
            }
            _ => Err(Unsayable),
        },
    }
}

/// `query` as one SEARCH key, or `None` when it drops out: a text term
/// that `plain` leaves empty says nothing, as in the store's reader and
/// in Gmail's text, and takes a `Not` around it with it.
fn key(query: &Query, today: NaiveDate) -> Result<Option<String>, Unsayable> {
    Ok(match query {
        Query::Term(term) => term_key(term, today)?,
        // An empty And holds for every message.
        Query::And(all) if all.is_empty() => Some("ALL".to_string()),
        Query::And(all) => {
            let keys = keys_of(all, today)?;
            match keys.len() {
                0 => None,
                1 => keys.into_iter().next(),
                _ => Some(format!("({})", keys.join(" "))),
            }
        }
        // An empty Or holds for none, which SEARCH has no key for.
        Query::Or(any) if any.is_empty() => return Err(Unsayable),
        Query::Or(any) => or_key(&keys_of(any, today)?),
        Query::Not(inner) => key(inner, today)?.map(|k| format!("NOT {k}")),
    })
}

/// The keys of `queries` that did not drop out.
fn keys_of(queries: &[Query], today: NaiveDate) -> Result<Vec<String>, Unsayable> {
    Ok(queries
        .iter()
        .map(|q| key(q, today))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect())
}

/// IMAP's OR takes two keys, so a longer list nests: `OR a OR b c`.
fn or_key(keys: &[String]) -> Option<String> {
    match keys {
        [] => None,
        [one] => Some(one.clone()),
        [first, rest @ ..] => Some(format!("OR {first} {}", or_key(rest)?)),
    }
}

fn term_key(term: &Term, today: NaiveDate) -> Result<Option<String>, Unsayable> {
    let text = |name: &str, value: &str| {
        let value = plain(value);
        (!value.is_empty()).then(|| format!("{name} {}", string(&value)))
    };
    Ok(match term {
        Term::From(who) => text("FROM", who),
        Term::To(who) => text("TO", who),
        Term::Subject(words) => text("SUBJECT", words),
        Term::Words(words) => text("TEXT", words),
        Term::Since(day) => Some(format!("SINCE {}", imap_date(*day))),
        Term::Before(day) => Some(format!("BEFORE {}", imap_date(*day))),
        // SEARCH counts whole days, so this takes in the rest of the first
        // day too, where Gmail and the store count back to the hour.
        Term::NewerThan(days) => {
            let first = today
                .checked_sub_days(chrono::Days::new(u64::from(*days)))
                .unwrap_or(NaiveDate::MIN);
            Some(format!("SINCE {}", imap_date(first)))
        }
        Term::Unread | Term::In(MailSet::Unseen) => Some("UNSEEN".to_string()),
        Term::Flagged => Some("FLAGGED".to_string()),
        Term::Larger(bytes) => Some(format!(
            "LARGER {}",
            u32::try_from((*bytes).max(0)).unwrap_or(u32::MAX)
        )),
        Term::In(MailSet::Keyword(keyword)) => Some(keyword_key(keyword)?),
        // One SEARCH looks in one mailbox, so a mailbox below the top level
        // has no key, and IMAP has none for an attachment or a category.
        Term::HasAttachment
        | Term::MailboxNamed(_)
        | Term::In(MailSet::Role(_) | MailSet::Mailbox(_) | MailSet::Category(_)) => {
            return Err(Unsayable);
        }
    })
}

/// A keyword as its SEARCH key: IMAP's own key for a system flag. IMAP
/// sends a keyword as an atom, so one with a space, a character outside
/// ASCII or one of `(){%*"\]` has no key; the client would refuse it, as
/// it refuses such a flag.
fn keyword_key(keyword: &str) -> Result<String, Unsayable> {
    let flag = flag_of(keyword);
    if let Some(system) = flag.strip_prefix('\\') {
        return Ok(system.to_ascii_uppercase());
    }
    let bad = |c: char| !c.is_ascii_graphic() || "(){%*\"\\]".contains(c);
    match keyword.is_empty() || keyword.chars().any(bad) {
        true => Err(Unsayable),
        false => Ok(format!("KEYWORD {keyword}")),
    }
}

impl<I: ImapApi, S: Submit> Imap<I, S> {
    /// An explicit mailbox, newest UIDs first, without a date condition.
    /// One extra id tells whether another page follows. The cursor holds
    /// UIDVALIDITY as well as the last UID, so a reset cannot splice new
    /// messages into a listing made under the old names.
    pub(super) async fn browse_page(
        &self,
        mailbox: &str,
        cursor: Option<&str>,
        limit: usize,
        keys: &str,
    ) -> Result<Backfill, BackendError> {
        self.ensure_listed().await?;
        if self
            .known()
            .folders
            .iter()
            .any(|f| f.id == mailbox && f.parent_only)
        {
            return Ok(Backfill {
                refs: Vec::new(),
                next: None,
            });
        }
        let selected = self.select(mailbox, None).await?;
        let top = match cursor {
            Some(cursor) => {
                let at = Location::parse(cursor).ok_or(BackendError::StateLost)?;
                if at.mailbox != mailbox || at.uidvalidity != selected.uidvalidity {
                    return Err(BackendError::StateLost);
                }
                at.uid.saturating_sub(1)
            }
            None => self.top_uid(mailbox, &selected).await?,
        };
        let limit = limit.max(1);
        let uids = self
            .newest_matching(mailbox, keys, top, limit.saturating_add(1))
            .await?;
        let more = uids.len() > limit;
        let refs: Vec<_> = uids
            .into_iter()
            .take(limit)
            .map(|uid| {
                let id = Location {
                    mailbox: mailbox.to_string(),
                    uidvalidity: selected.uidvalidity,
                    uid,
                }
                .to_string();
                RemoteRef {
                    thread_id: id.clone(),
                    id,
                }
            })
            .collect();
        let next = more
            .then(|| refs.last().map(|hit| hit.id.clone()))
            .flatten();
        Ok(Backfill { refs, next })
    }

    /// At most `limit` messages the query tree matches on the server, the
    /// newest UIDs of each mailbox first. A search typed in Gmail's syntax
    /// never reaches an IMAP server, and a tree IMAP cannot say answers
    /// `Unsupported`, which the caller reads as "ask the store".
    pub(super) async fn search_server(
        &self,
        query: &SearchQuery,
        limit: usize,
    ) -> Result<Vec<RemoteRef>, BackendError> {
        let SearchQuery::Tree(tree) = query else {
            return Err(BackendError::Unsupported);
        };
        let today = chrono::Local::now().date_naive();
        let printed = print_parts(tree, today).map_err(|_| BackendError::Unsupported)?;
        let split = printed.len() > 1;
        let mut gathered = 0;
        let mut pages: Vec<VecDeque<RemoteRef>> = Vec::new();
        for part in printed {
            let mailboxes: Vec<String> = match &part.within {
                // A name no mailbox goes by finds nothing.
                Some(place) => self.mailbox_of(place).await?.into_iter().collect(),
                None => self.searched().await?,
            };
            let keys = format!("{} UNDELETED", part.keys);
            for mailbox in mailboxes {
                if !split && gathered >= limit {
                    break;
                }
                let selected = match self.select(&mailbox, None).await {
                    // A folder the account may see and not read must not end
                    // a search of the others. A query that names one folder
                    // still says so.
                    Err(err @ (BackendError::NotFound | BackendError::Refused(_)))
                        if part.within.is_none() =>
                    {
                        tracing::warn!(%mailbox, %err, "a search passes over a folder the server will not open");
                        continue;
                    }
                    other => other?,
                };
                let top = self.top_uid(&mailbox, &selected).await?;
                let uids = self
                    .newest_matching(
                        &mailbox,
                        &keys,
                        top,
                        if split { limit } else { limit - gathered },
                    )
                    .await?;
                gathered += uids.len();
                pages.push(
                    uids.into_iter()
                        .map(|uid| {
                            let id = Location {
                                mailbox: mailbox.clone(),
                                uidvalidity: selected.uidvalidity,
                                uid,
                            }
                            .to_string();
                            RemoteRef {
                                thread_id: id.clone(),
                                id,
                            }
                        })
                        .collect(),
                );
            }
        }
        if !split {
            return Ok(pages.into_iter().flatten().collect());
        }
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        while found.len() < limit && pages.iter().any(|page| !page.is_empty()) {
            for page in &mut pages {
                if let Some(hit) = page.pop_front()
                    && seen.insert(hit.id.clone())
                {
                    found.push(hit);
                }
                if found.len() == limit {
                    break;
                }
            }
        }
        Ok(found)
    }

    /// At most `room` of the newest UIDs at or below `top` in `mailbox`
    /// that match `keys`. Start near the top and widen through gaps, up
    /// to [`window::WINDOW`] UIDs per SEARCH. A dense mailbox answers only
    /// a few pages' worth of ids rather than fifty thousand at each scroll,
    /// and a sparse one stays within the client's answer budget.
    pub(super) async fn newest_matching(
        &self,
        mailbox: &str,
        keys: &str,
        top: u32,
        room: usize,
    ) -> Result<Vec<u32>, BackendError> {
        let mut matched = Vec::new();
        let mut high = top;
        let mut span = u32::try_from(room)
            .unwrap_or(u32::MAX)
            .saturating_mul(4)
            .clamp(1, window::WINDOW);
        while high >= 1 && matched.len() < room {
            let low = high.saturating_sub(span - 1).max(1);
            let mut uids = self
                .api
                .search(mailbox, &format!("UID {low}:{high} {keys}"))
                .await?;
            uids.retain(|uid| (low..=high).contains(uid));
            uids.sort_unstable_by(|a, b| b.cmp(a));
            uids.dedup();
            matched.extend(uids.into_iter().take(room - matched.len()));
            if low == 1 {
                break;
            }
            high = low - 1;
            span = span.saturating_mul(2).min(window::WINDOW);
        }
        Ok(matched)
    }

    /// The mailbox a query's top level names, or `None` for a name no
    /// listed mailbox goes by. A role the server has no mailbox for cannot
    /// be searched there, and the store answers.
    async fn mailbox_of(&self, place: &Place) -> Result<Option<String>, BackendError> {
        self.ensure_listed().await?;
        match place {
            Place::Set(MailSet::Role(role)) => self
                .mailbox_for(*role)
                .map(Some)
                .ok_or(BackendError::Unsupported),
            Place::Set(MailSet::Mailbox(id)) => Ok(Some(id.clone())),
            Place::Set(_) => Err(BackendError::Unsupported),
            Place::Named(name) => {
                let wanted = name.to_lowercase();
                let known = self.known();
                Ok(known
                    .folders
                    .iter()
                    .find(|f| {
                        !f.parent_only
                            && display_name(&f.id, known.delimiter).to_lowercase() == wanted
                    })
                    .map(|f| f.id.clone()))
            }
        }
    }

    /// Where a search that names no mailbox looks: the mailbox holding all
    /// mail where the server has one, else every mailbox that holds mail
    /// except Trash, Junk and a flagged view.
    async fn searched(&self) -> Result<Vec<String>, BackendError> {
        self.ensure_listed().await?;
        let known = self.known();
        if let Some(all) = known.folders.iter().find(|f| f.role == Some(Role::All)) {
            return Ok(vec![all.id.clone()]);
        }
        Ok(known
            .folders
            .iter()
            .filter(|f| {
                !f.parent_only && !f.flagged && !matches!(f.role, Some(Role::Trash | Role::Junk))
            })
            .map(|f| f.id.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use mailrs_domain::query::{Query, Term};
    use mailrs_domain::{MailSet, Role};

    use super::{Place, Printed, Unsayable, print, print_parts};

    fn term(term: Term) -> Query {
        Query::Term(term)
    }

    /// The day the tests print against.
    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 24).unwrap()
    }

    fn keys(query: &Query) -> String {
        print(query, today()).unwrap().keys
    }

    #[test]
    fn each_term_has_its_key_and_an_and_lists_them() {
        let query = Query::And(vec![
            term(Term::From("ann@example.com".into())),
            term(Term::Subject("kites".into())),
            term(Term::Since(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap())),
            term(Term::Before(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap())),
            term(Term::Unread),
            term(Term::Larger(2_000_000)),
        ]);
        assert_eq!(
            print(&query, today()),
            Ok(Printed {
                within: None,
                keys: "FROM \"ann@example.com\" SUBJECT \"kites\" SINCE 1-Feb-2026 \
                       BEFORE 1-Mar-2026 UNSEEN LARGER 2000000"
                    .into(),
            })
        );
    }

    #[test]
    fn or_nests_two_at_a_time_and_not_and_and_nest_inside_it() {
        let query = Query::Or(vec![
            term(Term::From("a".into())),
            Query::Not(Box::new(term(Term::Flagged))),
            Query::And(vec![
                term(Term::To("b".into())),
                term(Term::Words("moss".into())),
            ]),
        ]);
        assert_eq!(
            keys(&query),
            "OR FROM \"a\" OR NOT FLAGGED (TO \"b\" TEXT \"moss\")"
        );
    }

    #[test]
    fn a_mailbox_at_the_top_picks_where_to_search() {
        let query = Query::And(vec![
            term(Term::In(MailSet::Role(Role::Sent))),
            term(Term::Words("kites".into())),
        ]);
        assert_eq!(
            print(&query, today()),
            Ok(Printed {
                within: Some(Place::Set(MailSet::Role(Role::Sent))),
                keys: "TEXT \"kites\"".into(),
            })
        );
        let alone = term(Term::In(MailSet::Mailbox("Receipts".into())));
        assert_eq!(print(&alone, today()).unwrap().keys, "ALL");
    }

    #[test]
    fn inbox_or_sent_searches_both_mailboxes() {
        let query = Query::And(vec![
            Query::Or(vec![
                Query::is_in(MailSet::Role(Role::Inbox)),
                Query::is_in(MailSet::Role(Role::Sent)),
            ]),
            Query::term(Term::Unread),
        ]);
        let parts = print_parts(&query, today()).unwrap();
        assert_eq!(
            parts
                .iter()
                .map(|part| part.within.clone())
                .collect::<Vec<_>>(),
            vec![
                Some(Place::Set(MailSet::Role(Role::Inbox))),
                Some(Place::Set(MailSet::Role(Role::Sent))),
            ]
        );
        assert!(parts.iter().all(|part| part.keys == "UNSEEN"));
    }

    #[test]
    fn newer_than_counts_back_from_today_and_a_named_mailbox_picks_the_place() {
        assert_eq!(keys(&term(Term::NewerThan(7))), "SINCE 17-Sep-2026");
        assert_eq!(
            print(&term(Term::MailboxNamed("Work/Clients".into())), today()),
            Ok(Printed {
                within: Some(Place::Named("Work/Clients".into())),
                keys: "ALL".into(),
            })
        );
        let deeper = Query::Or(vec![
            term(Term::MailboxNamed("Work".into())),
            term(Term::Unread),
        ]);
        assert_eq!(print(&deeper, today()), Err(Unsayable));
    }

    #[test]
    fn keywords_are_flags_or_keywords_and_text_beyond_ascii_stays_quoted() {
        assert_eq!(keys(&term(Term::In(MailSet::flagged()))), "FLAGGED");
        assert_eq!(keys(&term(Term::In(MailSet::muted()))), "KEYWORD $muted");
        assert_eq!(keys(&term(Term::In(MailSet::Unseen))), "UNSEEN");
        // The client turns this string into a literal under CHARSET UTF-8.
        assert_eq!(keys(&term(Term::From("José".into()))), "FROM \"José\"");
    }

    #[test]
    fn text_is_cleaned_first_and_a_term_left_empty_drops_out_with_its_not() {
        assert_eq!(keys(&term(Term::From(" ann \" ".into()))), "FROM \"ann\"");
        let query = Query::And(vec![
            Query::Not(Box::new(term(Term::Subject("()".into())))),
            term(Term::Flagged),
        ]);
        assert_eq!(keys(&query), "FLAGGED");
    }

    #[test]
    fn what_imap_cannot_say_makes_the_whole_query_unsayable() {
        assert_eq!(print(&term(Term::HasAttachment), today()), Err(Unsayable));
        assert_eq!(
            print(
                &term(Term::In(MailSet::Category("CATEGORY_SOCIAL".into()))),
                today()
            ),
            Err(Unsayable)
        );
        let two_places = Query::Or(vec![
            term(Term::In(MailSet::Role(Role::Inbox))),
            term(Term::In(MailSet::Role(Role::Archive))),
        ]);
        assert_eq!(print(&two_places, today()), Err(Unsayable));
        assert_eq!(print(&Query::Or(vec![]), today()), Err(Unsayable));
    }

    #[test]
    fn a_keyword_that_is_not_an_imap_atom_is_unsayable() {
        for keyword in [
            "two words",
            "caf\u{e9}",
            "a\"quote",
            "(paren",
            "back\\slash",
            "",
        ] {
            let query = term(Term::In(MailSet::Keyword(keyword.into())));
            assert_eq!(print(&query, today()), Err(Unsayable), "{keyword:?}");
        }
    }
}
