//! What the Contacts run writes: deleting, turning contacts on
//! or off for an account, merging, linking, saving from mail, the VIP
//! button, remote images and the form's Save. Each write that changes the
//! book says so, reads the book again, and offers Undo for ten seconds in
//! the lane. A delete takes the contacts off the screen at once and waits
//! for the lane to close before it goes to the account, so Undo has nothing
//! to make again. A write whose answer arrives after the window closed
//! stays written and says nothing.

use mailrs_domain::AccountId;
use mailrs_store::address_book::{Contact, Link};

use super::*;
use crate::contacts::form::PhotoChange;
use crate::contacts::lists::Asking;
use crate::contacts::page::vip_toggles;
use crate::contacts::people::editable_members;
use crate::contacts::{form, lists, pairs};

/// How long the lane holds its words and its one Undo.
pub const LANE_SECONDS: u64 = 10;

/// What Undo takes back.
#[derive(Debug, Clone, PartialEq)]
pub enum Undo {
    /// Drop the delete that waits for the lane to close.
    KeepDeleted,
    /// Take back turning contacts on: forget it, and turn them off.
    ForgetOn(AccountId),
    /// Turn contacts on again after turning them off.
    TurnOn(AccountId),
    /// Take a link between two contacts away.
    Unlink(Link),
    /// Delete the contact a save made, and only that one.
    DeleteMade(Box<Contact>),
}

/// What a form's Save came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// Saved, or nothing to save: the form closed.
    Done,
    /// Not saved. The words stay in the form.
    Fail(String),
}

impl<P: Port, D: Desk> ContactsRun<P, D> {
    /// Says `words` in the lane, with the one thing Undo takes back. A lane
    /// that replaces one holding a delete lets it go.
    pub(super) async fn tell(&self, words: String, undo: Option<Undo>) {
        self.show_lane(words, undo);
        self.send_held_deletes().await;
    }

    fn show_lane(&self, words: String, undo: Option<Undo>) {
        let token = {
            let mut state = self.state.borrow_mut();
            state.lane_token += 1;
            state.undo = undo.clone();
            state.lane_token
        };
        if let Some(desk) = self.desk() {
            desk.lane(Some(Lane {
                words,
                undo: undo.is_some(),
                token,
                seconds: LANE_SECONDS,
            }));
        }
    }

    /// The lane's time is up, and a delete it held goes. Only the newest
    /// lane goes: an older lane's timer firing leaves a newer one alone.
    pub async fn lane_ended(&self, token: u64) {
        {
            let mut state = self.state.borrow_mut();
            if state.lane_token != token {
                return;
            }
            state.undo = None;
        }
        if let Some(desk) = self.desk() {
            desk.lane(None);
        }
        self.send_held_deletes().await;
    }

    /// Takes `contacts` off the screen and holds their delete while the
    /// lane is up. It goes to the account when the lane closes, when
    /// another replaces it, and before the window or the app goes.
    async fn hold_delete(&self, contacts: Vec<Contact>, words: String) {
        let before = {
            let mut state = self.state.borrow_mut();
            std::mem::replace(&mut state.deleting, contacts)
        };
        self.show_lane(words, Some(Undo::KeepDeleted));
        self.reload().await;
        self.send_deletes(before).await;
    }

    /// Whether a delete waits for the lane to close.
    pub fn holds_deletes(&self) -> bool {
        !self.state.borrow().deleting.is_empty()
    }

    /// Sends the delete the lane holds, if it does. Works on a closed
    /// window too, whose lane cannot run out any more.
    pub async fn send_held_deletes(&self) {
        let held = std::mem::take(&mut self.state.borrow_mut().deleting);
        self.send_deletes(held).await;
    }

    /// Deletes `contacts` in their accounts. One the account refuses to
    /// delete comes back, and the lane says why.
    async fn send_deletes(&self, contacts: Vec<Contact>) {
        if contacts.is_empty() {
            return;
        }
        let storing = self.env.port.storing();
        self.state.borrow_mut().going.extend(contacts.clone());
        let failure = ops::delete_all(&self.env.port, contacts.clone()).await;
        self.state
            .borrow_mut()
            .going
            .retain(|c| !contacts.contains(c));
        drop(storing);
        if let Some(desk) = self.desk() {
            desk.contacts_changed();
            // The list hid them already, so the next read sees no birthday
            // change, and the calendar still shows the ones that just went.
            if contacts.iter().any(|c| !c.details.birthday.is_empty()) {
                desk.birthdays_changed();
            }
        }
        self.reload().await;
        if let Some(failure) = failure {
            self.show_lane(failure, None);
        }
    }

    /// Takes back what the lane offers.
    pub async fn undo(&self) {
        let undo = self.state.borrow_mut().undo.take();
        let Some(undo) = undo else { return };
        if let Some(desk) = self.desk() {
            desk.lane(None);
        }
        match undo {
            Undo::KeepDeleted => {
                self.state.borrow_mut().deleting.clear();
                self.reload().await;
            }
            Undo::ForgetOn(id) => {
                let email = self.account_email(id);
                self.state.borrow_mut().switches.forget_on(id);
                if let Some(email) = email {
                    self.env
                        .port
                        .change(Change::AccountContacts { email, on: false });
                }
                self.reload().await;
            }
            Undo::TurnOn(id) => self.turn_on(id).await,
            Undo::Unlink(link) => {
                let _ = ops::unlink(&self.env.port, link).await;
                self.state.borrow_mut().list = List::SamePerson;
                self.reload().await;
            }
            Undo::DeleteMade(made) => {
                let result = ops::delete(&self.env.port, *made).await;
                self.after_write(result.map_err(|e| e.to_string())).await;
            }
        }
    }

    /// What every write ends with: tells the composers, and reads the
    /// book again. A failure is said in the lane instead.
    async fn after_write(&self, result: Result<(), String>) {
        if let Err(words) = result {
            self.say(words).await;
            return;
        }
        if let Some(desk) = self.desk() {
            desk.contacts_changed();
        }
        self.reload().await;
    }

    fn account_email(&self, id: AccountId) -> Option<String> {
        self.state
            .borrow()
            .data
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.email.clone())
    }

    fn contact_of(&self, key: &ContactKey) -> Option<Contact> {
        self.state
            .borrow()
            .data
            .contacts
            .iter()
            .find(|c| c.account_id == key.0 && c.resource == key.1)
            .cloned()
    }

    // Delete

    /// Deletes the contacts of `keys` once the lane closes, and offers
    /// Undo until then.
    pub async fn delete(&self, keys: Vec<ContactKey>) {
        let contacts: Vec<Contact> = keys.iter().filter_map(|k| self.contact_of(k)).collect();
        self.delete_contacts(contacts).await;
    }

    /// Deletes the contact each picked row shows, and ends Select.
    pub async fn delete_picked(&self) {
        let targets: Vec<Contact> = {
            let state = self.state.borrow();
            let picked = state.picked.clone().unwrap_or_default();
            state
                .rows
                .iter()
                .filter(|r| picked.contains(&r.id))
                .filter_map(|row| match row.kind {
                    // The row's own record: the one whose name it shows.
                    RowKind::Person(i) => Some(&state.data.contacts[state.people[i].shown]),
                    _ => None,
                })
                .filter(|c| !c.details.read_only)
                .cloned()
                .collect()
        };
        self.state.borrow_mut().picked = None;
        if targets.is_empty() {
            self.draw_list();
            return;
        }
        self.delete_contacts(targets).await;
    }

    async fn delete_contacts(&self, contacts: Vec<Contact>) {
        if contacts.is_empty() {
            return;
        }
        let words = match contacts.as_slice() {
            [one] => pairs::deleted_one_words(one, self.still_has(one).as_deref()),
            many => pairs::deleted_words(many),
        };
        {
            let mut state = self.state.borrow_mut();
            // Whether the person on the page is one of those deleted.
            let shown_goes = state
                .selected
                .as_ref()
                .and_then(|id| state.rows.iter().find(|r| &r.id == id))
                .and_then(|row| match row.kind {
                    RowKind::Person(i) => Some(&state.people[i]),
                    _ => None,
                })
                .is_some_and(|person| {
                    person.members.iter().any(|&m| {
                        let held = &state.data.contacts[m];
                        contacts
                            .iter()
                            .any(|c| c.account_id == held.account_id && c.resource == held.resource)
                    })
                });
            if shown_goes {
                state.pane = Pane::View;
                state.selected = None;
            }
            state.picked = None;
        }
        self.hold_delete(contacts, words).await;
    }

    /// The short name of another account that still has the person of
    /// `contact`.
    fn still_has(&self, contact: &Contact) -> Option<String> {
        let state = self.state.borrow();
        let key = (contact.account_id, contact.resource.clone());
        let person = state.data.grouped.iter().find(|p| {
            p.members.iter().any(|&i| {
                (
                    state.data.contacts[i].account_id,
                    state.data.contacts[i].resource.clone(),
                ) == key
            })
        })?;
        editable_members(person, &state.data.contacts, &state.data.links)
            .into_iter()
            .map(|i| &state.data.contacts[i])
            .find(|o| o.account_id != contact.account_id)
            .map(|o| crate::format::account_label(o.account_id).short)
    }

    // Turning contacts on and off

    /// Turns contacts on for `account`. Undo turns them off again.
    pub async fn turn_on(&self, account: AccountId) {
        let Some(email) = self.account_email(account) else {
            return;
        };
        let (name, local) = {
            let mut state = self.state.borrow_mut();
            state.switches.turn_on(account);
            (
                crate::format::account_label(account).short,
                state.data.local.contains(&account),
            )
        };
        self.env
            .port
            .change(Change::AccountContacts { email, on: true });
        self.tell(
            lists::turn_on_words(&name, local),
            Some(Undo::ForgetOn(account)),
        )
        .await;
        self.reload().await;
    }

    /// The question before contacts are turned off for `account`.
    pub fn turn_off_question(&self, account: AccountId) -> Asking {
        let state = self.state.borrow();
        lists::turn_off_question(
            &crate::format::account_label(account).short,
            state.data.local.contains(&account),
        )
    }

    /// Turns contacts off for `account`, the way Preferences does, which
    /// forgets the copy on this computer. Undo turns them on again.
    pub async fn turn_off(&self, account: AccountId) {
        let Some(email) = self.account_email(account) else {
            return;
        };
        {
            let mut state = self.state.borrow_mut();
            state.switches.turn_off(account);
            state.list = List::Account(account);
        }
        self.env
            .port
            .change(Change::AccountContacts { email, on: false });
        self.tell(
            lists::turned_off_words(&crate::format::account_label(account).short),
            Some(Undo::TurnOn(account)),
        )
        .await;
        self.reload().await;
    }

    // Merge, link and save from mail

    /// Merges the two contacts of a merge row: the one that stays takes what
    /// only the other holds, and the other is deleted once the lane closes.
    pub async fn merge(&self, id: &str) {
        let (keep, drop, shown) = {
            let state = self.state.borrow();
            let Some(RowKind::Merge(i)) = state.rows.iter().find(|r| r.id == id).map(|r| r.kind)
            else {
                return;
            };
            let page = pairs::merge_page(
                &state.data,
                &state.data.merges[i],
                state.keep.get(id).copied(),
            );
            (
                state.data.contacts[page.keep].clone(),
                state.data.contacts[page.drop].clone(),
                state.selected.clone(),
            )
        };
        let words = pairs::merged_words(&keep, &drop);
        let merged = ops::merge_into(&keep, &drop);
        // The kept contact takes what it lacks first. When that write
        // fails nothing is deleted.
        if merged.changes_anything() {
            let account = keep.account_id;
            let port = &self.env.port;
            let saved = ops::save(port, account, Some(keep), merged.fields, merged.contact).await;
            if self.closed.get() {
                return;
            }
            if let Err(err) = saved {
                return self.say(err.to_string()).await;
            }
            if let Some(desk) = self.desk() {
                desk.contacts_changed();
            }
        }
        {
            let mut state = self.state.borrow_mut();
            // The person may have opened someone else meanwhile.
            if state.selected == shown {
                state.selected = None;
                state.list = List::Account(drop.account_id);
            }
        }
        self.hold_delete(vec![drop], words).await;
    }

    /// Links the two contacts of a same-person row into one row. Undo
    /// takes the link away.
    pub async fn link(&self, id: &str) {
        let (a, b, shown_a) = {
            let state = self.state.borrow();
            let Some(RowKind::Pair(i)) = state.rows.iter().find(|r| r.id == id).map(|r| r.kind)
            else {
                return;
            };
            let pair = &state.data.pairs[i];
            (
                state.data.contacts[pair.a].clone(),
                state.data.contacts[pair.b].clone(),
                state.shown_a.get(id).copied().unwrap_or(true),
            )
        };
        let link = pairs::link_for(&a, &b, shown_a);
        let words = pairs::linked_words(&a, &b, shown_a);
        let result = ops::link_pair(&self.env.port, link.clone()).await;
        if self.closed.get() {
            return;
        }
        match result {
            Ok(()) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.selected = None;
                    state.list = List::All;
                }
                self.reload().await;
                self.tell(words, Some(Undo::Unlink(link))).await;
            }
            Err(err) => self.say(err.to_string()).await,
        }
    }

    /// Saves the correspondent of a From mail row as a contact of
    /// `account`. Undo deletes the contact the save made.
    pub async fn save_from_mail(&self, id: &str, account: AccountId) {
        let (name, email) = {
            let state = self.state.borrow();
            let Some(RowKind::Mail(i)) = state.rows.iter().find(|r| r.id == id).map(|r| r.kind)
            else {
                return;
            };
            let c = &state.data.correspondents[i];
            let name = c
                .name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| c.email.clone());
            (name, c.email.clone())
        };
        let result = ops::save_correspondent(&self.env.port, account, &name, &email).await;
        if self.closed.get() {
            return;
        }
        match result {
            Ok(made) => {
                if let Some(desk) = self.desk() {
                    desk.contacts_changed();
                }
                self.reload().await;
                self.tell(
                    pairs::saved_words(&name, account),
                    Some(Undo::DeleteMade(Box::new(made))),
                )
                .await;
            }
            Err(err) => self.say(err.to_string()).await,
        }
    }

    // The person's page

    /// The VIP button: removes every VIP address of the person, or adds
    /// the shown one.
    pub async fn toggle_vip(&self, id: &str) {
        let toggles = {
            let state = self.state.borrow();
            let Some(RowKind::Person(i)) = state.rows.iter().find(|r| r.id == id).map(|r| r.kind)
            else {
                return;
            };
            let settings = &state.context.settings;
            vip_toggles(&state.people[i], &state.data.contacts, &|e| {
                settings.is_vip(e)
            })
        };
        for (email, name) in toggles {
            self.env.port.change(Change::ToggleVip { email, name });
        }
        self.rebuild().await;
    }

    /// Allows or blocks remote images for every address of the person.
    pub async fn set_images(&self, id: &str, on: bool) {
        let emails = {
            let state = self.state.borrow();
            let Some(RowKind::Person(i)) = state.rows.iter().find(|r| r.id == id).map(|r| r.kind)
            else {
                return;
            };
            state.people[i].emails(&state.data.contacts)
        };
        let now = self.env.port.now();
        let result = ops::set_images(&self.env.port, emails, on, now).await;
        if self.closed.get() {
            return;
        }
        match result {
            Ok(list) => {
                self.state.borrow_mut().data.images = list;
                if let Some(desk) = self.desk() {
                    desk.images_changed();
                }
                self.page_changed().await;
            }
            Err(err) => self.say(err.to_string()).await,
        }
    }

    // The form

    /// The form's Save. `target` is the account chosen for a new contact.
    pub async fn save_form(
        &self,
        values: form::Values,
        photo: PhotoChange,
        target: AccountId,
    ) -> Saved {
        let (original, owner, reads, demo, key, form_id) = {
            let state = self.state.borrow();
            // The contact as the form opened on it; a book read since then
            // may hold a newer one, which this save must not undo.
            let original = match &state.pane {
                Pane::Edit(_) => state.form_original.clone(),
                _ => None,
            };
            let Some(owner) = state.data.accounts.iter().find(|a| a.id == target).cloned() else {
                return Saved::Fail(gettext("Turn contacts on for an account first."));
            };
            let reads = state.context.settings.reads_contacts(&owner.email);
            (
                original,
                owner,
                reads,
                state.context.demo,
                state.form_key.clone(),
                state.form_id,
            )
        };
        let values = values.cleaned();
        if let Err(words) = form::check(&values, reads, demo) {
            return Saved::Fail(words);
        }
        let (mut fields, demo_contact) =
            match form::plan(original.as_ref(), owner.id, values, &photo, &key) {
                form::Plan::Nothing => {
                    self.state.borrow_mut().pane = Pane::View;
                    self.state.borrow_mut().form_dirty = false;
                    let pending = self.draw_page();
                    self.fill(pending).await;
                    return Saved::Done;
                }
                form::Plan::Write { fields, demo } => (*fields, *demo),
            };
        if original.is_none() {
            fields.creation_key = Some(key);
        }
        let result = ops::save(&self.env.port, owner.id, original, fields, demo_contact).await;
        if self.closed.get() {
            return Saved::Done;
        }
        // Someone else's form is up now, or none: leave it alone.
        let here = {
            let state = self.state.borrow();
            state.form_id == form_id && state.pane != Pane::View
        };
        if !here {
            match result {
                Ok(_) => {
                    if let Some(desk) = self.desk() {
                        desk.contacts_changed();
                    }
                    self.reload().await;
                }
                Err(err) => self.say(form::saved_error(&err.to_string())).await,
            }
            return Saved::Done;
        }
        match result {
            Ok(_) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.pane = Pane::View;
                    state.form_dirty = false;
                }
                if let Some(desk) = self.desk() {
                    desk.contacts_changed();
                }
                self.reload().await;
                Saved::Done
            }
            Err(err) => Saved::Fail(form::saved_error(&err.to_string())),
        }
    }
}
