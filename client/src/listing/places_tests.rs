use mailrs_domain::{Label, LabelKind, Role, ThreadSummary};

use super::{Folders, Place};

fn label(id: &str, name: &str, role: Option<Role>) -> Label {
    Label {
        role,
        account_id: 1,
        id: id.into(),
        name: name.into(),
        kind: match role {
            Some(_) => LabelKind::System,
            None => LabelKind::User,
        },
        color: None,
    }
}

fn listed() -> Vec<Label> {
    let mut listed = vec![
        label("INBOX", "INBOX", Some(Role::Inbox)),
        label("SENT", "SENT", Some(Role::Sent)),
        label("DRAFT", "DRAFT", Some(Role::Drafts)),
        label("TRASH", "TRASH", Some(Role::Trash)),
        label("SPAM", "SPAM", Some(Role::Junk)),
        label("IMPORTANT", "IMPORTANT", Some(Role::Important)),
        label("ALL", "All Mail", Some(Role::All)),
        label("c", "Clients", None),
        label("cn", "Clients/Northwind", None),
        label("cni", "Clients/Northwind/Invoices", None),
        label("cfi", "Clients/Fabrikam/Invoices", None),
        label("t", "Travel", None),
        label("p", "Porto 2027", None),
        label("r", "Inbox/R&D <new>", None),
    ];
    let mut tag = label("tag", "Red category", None);
    tag.kind = LabelKind::Tag;
    listed.push(tag);
    let mut group = label("group", "Shelf", None);
    group.kind = LabelKind::Group;
    listed.push(group);
    listed
}

fn folders(labels: bool) -> Folders {
    let listed = listed();
    Folders::new([(1, listed.as_slice(), labels)])
}

fn row(ids: &[&str]) -> ThreadSummary {
    ThreadSummary {
        account_id: 1,
        id: "t".into(),
        mailboxes: ids.iter().map(|id| id.to_string()).collect(),
        ..ThreadSummary::default()
    }
}

fn names(places: Vec<Place>) -> Vec<String> {
    places.into_iter().map(|p| p.name).collect()
}

#[test]
fn the_inbox_comes_first_and_the_rest_by_name() {
    let places = folders(true).of(&row(&["t", "p", "INBOX"]));
    assert_eq!(names(places), ["Inbox", "Porto 2027", "Travel"]);
}

#[test]
fn a_name_that_occurs_twice_says_its_parent_and_the_path_is_whole() {
    let places = folders(false).of(&row(&["cni"]));
    assert_eq!(places[0].name, "Northwind › Invoices");
    assert_eq!(places[0].leaf, "Invoices");
    assert_eq!(places[0].path, "Clients › Northwind › Invoices");
    assert_eq!(places[0].icon, "folder-symbolic");
    let once = folders(true).of(&row(&["cn"]));
    assert_eq!(once[0].name, "Northwind");
    assert_eq!(once[0].icon, "penguin-mail-tag-symbolic");
}

#[test]
fn a_path_under_the_inbox_names_it_as_the_sidebar_does() {
    let places = folders(false).of(&row(&["r"]));
    assert_eq!(places[0].name, "R&D <new>");
    assert_eq!(places[0].path, "Inbox › R&D <new>");
}

#[test]
fn sent_and_drafts_give_way_and_what_is_no_folder_is_left_out() {
    let filed = folders(true);
    let both = filed.of(&row(&["SENT", "DRAFT", "t"]));
    assert_eq!(names(both), ["Travel"]);
    assert_eq!(names(filed.of(&row(&["SENT"]))), ["Sent"]);
    let none = row(&["IMPORTANT", "ALL", "tag", "group", "CATEGORY_UPDATES"]);
    assert_eq!(filed.of(&none), []);
    assert_eq!(filed.of(&row(&[])), [], "nothing is known");
}

#[test]
fn archived_gmail_mail_with_no_label_says_archive() {
    let gmail = folders(true);
    assert_eq!(names(gmail.of(&row(&[""]))), ["Archive"]);
    // Replied to and archived: the Archive mailbox lists it, so does the row.
    assert_eq!(names(gmail.of(&row(&["", "SENT"]))), ["Archive"]);
    assert_eq!(names(gmail.of(&row(&["", "t"]))), ["Travel"]);
    assert_eq!(names(gmail.of(&row(&["", "INBOX"]))), ["Inbox"]);
    assert_eq!(names(gmail.of(&row(&["SENT"]))), ["Sent"]);
    assert_eq!(
        folders(false).of(&row(&[""])),
        [],
        "a folder account has one"
    );
}

#[test]
fn one_message_in_the_trash_is_in_the_trash_alone() {
    let filed = folders(true);
    let mut one = row(&["t", "TRASH"]);
    assert_eq!(names(filed.of(&one)), ["Trash", "Travel"]);
    one.message_id = Some("m".into());
    assert_eq!(names(filed.of(&one)), ["Trash"]);
}

#[test]
fn a_conversation_partly_in_the_trash_says_where_the_rest_is() {
    let gmail = folders(true);
    let of = |ids: &[&str]| names(gmail.of(&row(ids)));
    // The reply stays in Sent when the conversation goes to the Trash.
    assert_eq!(of(&["SENT", "TRASH"]), ["Sent", "Trash"]);
    assert_eq!(of(&["", "TRASH"]), ["Archive", "Trash"]);
    assert_eq!(of(&["", "SENT", "TRASH"]), ["Archive", "Trash"]);
}

#[test]
fn mail_waiting_to_go_out_names_no_folder() {
    let filed = folders(true);
    let waiting = |change: fn(&mut ThreadSummary)| {
        let mut row = row(&["t"]);
        change(&mut row);
        filed.of(&row)
    };
    assert_eq!(waiting(|row| row.scheduled = true), []);
    assert_eq!(waiting(|row| row.held = true), []);
    assert_eq!(
        waiting(|row| row.id = mailrs_sync::mailbox::outbox_row(1)),
        []
    );
}
