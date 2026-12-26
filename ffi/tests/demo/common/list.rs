//! A thread list on screen, as the tests read it: a recording `ListSink`
//! keeps the rows the way a Swift list would, each call changing them as
//! its name says.

use std::sync::Arc;

use mailrs_ffi::{ListHandle, ListHeader, ListSink, MailboxKey, ThreadKey, ThreadRow};

use super::Running;

/// One call the sink heard.
#[derive(Debug, Clone)]
pub enum Heard {
    Opening,
    SetRows {
        rows: Vec<ThreadRow>,
        title: String,
        more: bool,
    },
    Append {
        rows: Vec<ThreadRow>,
    },
    Replace {
        rows: Vec<ThreadRow>,
    },
    DropRows {
        gone: Vec<ThreadKey>,
        next: Option<ThreadKey>,
    },
    Header {
        header: ListHeader,
    },
    Loading,
    Emptied,
    Failed {
        reason: String,
    },
    Showing {
        mailbox: MailboxKey,
    },
}

pub struct Recorder(pub async_channel::Sender<Heard>);

impl ListSink for Recorder {
    fn opening(&self) {
        let _ = self.0.try_send(Heard::Opening);
    }
    fn set_rows(&self, rows: Vec<ThreadRow>, title: String, more: bool) {
        let _ = self.0.try_send(Heard::SetRows { rows, title, more });
    }
    fn append(&self, rows: Vec<ThreadRow>, _more: bool) {
        let _ = self.0.try_send(Heard::Append { rows });
    }
    fn replace(&self, rows: Vec<ThreadRow>) {
        let _ = self.0.try_send(Heard::Replace { rows });
    }
    fn drop_rows(&self, gone: Vec<ThreadKey>, next: Option<ThreadKey>) {
        let _ = self.0.try_send(Heard::DropRows { gone, next });
    }
    fn header(&self, header: ListHeader) {
        let _ = self.0.try_send(Heard::Header { header });
    }
    fn loading(&self) {
        let _ = self.0.try_send(Heard::Loading);
    }
    fn emptied(&self) {
        let _ = self.0.try_send(Heard::Emptied);
    }
    fn failed(&self, reason: String) {
        let _ = self.0.try_send(Heard::Failed { reason });
    }
    fn showing(&self, mailbox: MailboxKey) {
        let _ = self.0.try_send(Heard::Showing { mailbox });
    }
}

/// A list on screen: what the sink heard, in order, and the rows those
/// calls leave.
pub struct Shown {
    pub list: Arc<ListHandle>,
    pub heard: async_channel::Receiver<Heard>,
    pub log: Vec<Heard>,
    pub rows: Vec<ThreadRow>,
}

impl Shown {
    pub fn open(running: &Running) -> Shown {
        let (sink, heard) = async_channel::unbounded();
        let list = Arc::clone(&running.mail).open_list(Arc::new(Recorder(sink)));
        Shown::new(list, heard)
    }

    pub fn new(list: Arc<ListHandle>, heard: async_channel::Receiver<Heard>) -> Shown {
        Shown {
            list,
            heard,
            log: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// Takes what the sink hears until `done` says the list is where the
    /// test wants it.
    pub fn until(&mut self, running: &mut Running, what: &str, done: impl Fn(&Shown) -> bool) {
        while !done(self) {
            let next = self.next(running, what);
            self.take(next);
        }
    }

    /// The next call the sink hears, waiting for `what`.
    pub fn next(&self, running: &mut Running, what: &str) -> Heard {
        let heard = self.heard.clone();
        running
            .wait_for(30, what, async move { heard.recv().await })
            .expect("the sink is open")
    }

    pub fn take(&mut self, heard: Heard) {
        match &heard {
            Heard::SetRows { rows, .. } | Heard::Replace { rows } => self.rows = rows.clone(),
            Heard::Append { rows } => self.rows.extend(rows.iter().cloned()),
            Heard::DropRows { gone, .. } => self.rows.retain(|row| !gone.contains(&key(row))),
            Heard::Opening | Heard::Header { .. } | Heard::Emptied => {}
            Heard::Loading => self.rows.clear(),
            Heard::Failed { reason } => panic!("listing failed: {reason}"),
            Heard::Showing { .. } => {}
        }
        self.log.push(heard);
    }

    /// The mailbox the list last said it shows.
    pub fn showing(&self) -> Option<&MailboxKey> {
        self.log.iter().rev().find_map(|heard| match heard {
            Heard::Showing { mailbox } => Some(mailbox),
            _ => None,
        })
    }

    pub fn set_rows(&self) -> usize {
        self.log
            .iter()
            .filter(|heard| matches!(heard, Heard::SetRows { .. }))
            .count()
    }
}

pub fn key(row: &ThreadRow) -> ThreadKey {
    ThreadKey {
        account: row.account,
        thread_id: row.thread_id.clone(),
        message_id: row.message_id.clone(),
    }
}
