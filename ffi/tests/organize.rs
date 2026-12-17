//! Making and moving labels and folders, and Manage Folders, as Swift asks
//! for them, under both owners.

mod common;

use std::sync::Arc;

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    DropZone, FolderCheckKind, MailboxKey, ManageFoldersHandle, ManageFoldersHold, OrganizeAnswer,
    OrganizeHandle, OrganizeHold, SidebarData,
};

fn sidebar(running: &mut Running) -> SidebarData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.sidebar(None).await })
        .expect("the sidebar reads")
}

/// The id of the account's own label called `title` once the sidebar lists it.
fn label_id(running: &mut Running, account: i64, title: &str) -> Option<String> {
    let side = sidebar(running);
    side.accounts
        .iter()
        .filter(|block| block.heading.account == account)
        .flat_map(|block| block.rows.iter())
        .find_map(|row| match &row.key {
            MailboxKey::Label { id, .. } if row.title == title => Some(id.clone()),
            _ => None,
        })
}

fn until_label(running: &mut Running, account: i64, title: &str) -> String {
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Some(id) = label_id(running, account, title) {
            return id;
        }
        assert!(
            std::time::Instant::now() < limit,
            "{title} never showed in the sidebar"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The first demo account that files by label, and the first that is IMAP.
fn gmail(running: &mut Running) -> i64 {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.accounts())
        .unwrap()
        .iter()
        .find(|a| a.email.contains("example.com"))
        .expect("the demo's Gmail account")
        .id
}

fn open_sheet(running: &mut Running, account: i64) -> Arc<OrganizeHandle> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.open_organize(account))
        .unwrap()
        .expect("the label sheet opens")
}

fn create(running: &mut Running, sheet: &Arc<OrganizeHandle>, name: &str) -> OrganizeAnswer {
    let (sheet, name) = (Arc::clone(sheet), name.to_string());
    running
        .wait(60, async move { sheet.create(name).await })
        .unwrap()
}

/// The first demo account Manage Folders opens for.
fn imap_folders(running: &mut Running) -> Option<(i64, Arc<ManageFoldersHandle>)> {
    let mail = Arc::clone(&running.mail);
    let ids: Vec<i64> = running
        .wait(30, mail.accounts())
        .unwrap()
        .iter()
        .map(|a| a.id)
        .collect();
    for id in ids {
        let mail = Arc::clone(&running.mail);
        if let Some(handle) = running.wait(30, mail.open_manage_folders(id)).unwrap() {
            return Some((id, handle));
        }
    }
    None
}

#[test]
fn a_new_folder_in_the_demo_shows_in_the_sidebar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = gmail(&mut running);
        let sheet = open_sheet(&mut running, account);
        let (form_sheet, parent) = (Arc::clone(&sheet), None::<String>);
        let form = running
            .wait(30, async move { form_sheet.new_form(parent).await })
            .unwrap();
        assert_eq!(form.heading, "New Label", "{mode:?}");
        assert_eq!(form.verb, "Create");
        let answer = create(&mut running, &sheet, "Projects");
        assert!(
            matches!(&answer, OrganizeAnswer::Done { line: Some(line) } if line.contains("Projects")),
            "{mode:?}: {answer:?}"
        );
        until_label(&mut running, account, "Projects");
    }
}

#[test]
fn a_folder_cannot_move_inside_itself() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = gmail(&mut running);
        let sheet = open_sheet(&mut running, account);
        create(&mut running, &sheet, "Outer");
        create(&mut running, &sheet, "Outer/Inner");
        let outer = until_label(&mut running, account, "Outer");
        let inner = until_label(&mut running, account, "Inner");
        let s = Arc::clone(&sheet);
        let answer = running
            .wait(30, async move {
                s.drop_on(outer, inner, DropZone::Inside).await
            })
            .unwrap();
        let OrganizeAnswer::Refused { line } = answer else {
            panic!("{mode:?}: Rust refuses it: {answer:?}");
        };
        assert!(line.to_lowercase().contains("inside"), "{mode:?}: {line}");
    }
}

#[test]
fn deleting_a_label_asks_first_then_removes_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = gmail(&mut running);
        let sheet = open_sheet(&mut running, account);
        create(&mut running, &sheet, "Scratch");
        let id = until_label(&mut running, account, "Scratch");
        let (s, i) = (Arc::clone(&sheet), id.clone());
        let question = running
            .wait(30, async move { s.delete_question(i).await })
            .unwrap()
            .expect("a question");
        assert_eq!(question.heading, "Delete “Scratch”?", "{mode:?}");
        assert!(question.destructive);
        let s = Arc::clone(&sheet);
        let answer = running.wait(60, async move { s.delete(id).await }).unwrap();
        assert!(
            matches!(&answer, OrganizeAnswer::Done { line: Some(l) } if l == "Deleted “Scratch”"),
            "{mode:?}: {answer:?}"
        );
    }
}

#[test]
fn manage_folders_lists_inbox_first() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_, handle) = imap_folders(&mut running).expect("the demo has an IMAP account");
        let h = Arc::clone(&handle);
        let page = running
            .wait(60, async move { h.load().await })
            .unwrap()
            .expect("the folders arrive");
        assert!(page.problem.is_none(), "{mode:?}: {:?}", page.problem);
        assert_eq!(
            page.rows[0].id.to_uppercase(),
            "INBOX",
            "{mode:?}: {:?}",
            page.rows
        );
        assert_eq!(page.rows[0].check, FolderCheckKind::AlwaysShown);
        assert!(page.rows[0].spoken.ends_with("always shown"), "{mode:?}");
    }
}

#[test]
fn unsubscribing_a_folder_is_kept() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_, handle) = imap_folders(&mut running).expect("the demo has an IMAP account");
        let h = Arc::clone(&handle);
        let page = running
            .wait(60, async move { h.load().await })
            .unwrap()
            .unwrap();
        let Some(row) = page
            .rows
            .iter()
            .find(|r| r.check == FolderCheckKind::Toggle)
        else {
            panic!("{mode:?}: a folder with a box: {:?}", page.rows);
        };
        let (id, was) = (row.id.clone(), row.on);
        let (h, i) = (Arc::clone(&handle), id.clone());
        let answer = running
            .wait(60, async move { h.set_subscribed(i, !was).await })
            .unwrap()
            .expect("an answer");
        assert!(answer.line.is_none(), "{mode:?}: {:?}", answer.line);
        let now = answer.page.rows.iter().find(|r| r.id == id).unwrap();
        assert_eq!(now.on, !was, "{mode:?}: the box shows what the server has");
    }
}

struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

fn held() -> (
    Arc<Hold>,
    async_channel::Receiver<()>,
    async_channel::Sender<()>,
) {
    let (reached, reaching) = async_channel::bounded(1);
    let (let_go, release) = async_channel::bounded(1);
    (Arc::new(Hold { reached, release }), reaching, let_go)
}

impl Hold {
    fn wait(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

impl OrganizeHold for Hold {
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        self.wait()
    }
}

impl ManageFoldersHold for Hold {
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        self.wait()
    }
}

#[test]
fn closing_the_organize_sheet_drops_its_answer_and_keeps_the_folder() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = gmail(&mut running);
        let (hold, reaching, let_go) = held();
        let mail = Arc::clone(&running.mail);
        let sheet = running
            .wait(30, mail.open_organize_holding(account, hold))
            .unwrap()
            .expect("the sheet opens");
        let late = running.call({
            let sheet = Arc::clone(&sheet);
            async move { sheet.create("Kept".into()).await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        sheet.close();
        let mail = Arc::clone(&running.mail);
        assert!(
            !running.wait(30, mail.accounts()).unwrap().is_empty(),
            "the owner still answers"
        );
        let _ = let_go.try_send(());
        let answer = running
            .wait(30, async { late.recv().await })
            .unwrap()
            .unwrap();
        assert_eq!(
            answer,
            OrganizeAnswer::Nothing,
            "{mode:?}: the answer was dropped"
        );
        until_label(&mut running, account, "Kept");
        running.mail.close();
    }
}

#[test]
fn closing_manage_folders_drops_the_list() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let ids: Vec<i64> = running
            .wait(30, mail.accounts())
            .unwrap()
            .iter()
            .map(|a| a.id)
            .collect();
        let mut handle = None;
        for id in ids {
            let (hold, reaching, let_go) = held();
            let mail = Arc::clone(&running.mail);
            if let Some(opened) = running
                .wait(30, mail.open_manage_folders_holding(id, hold))
                .unwrap()
            {
                handle = Some((opened, reaching, let_go));
                break;
            }
        }
        let (sheet, reaching, let_go) = handle.expect("an IMAP account");
        let late = running.call({
            let sheet = Arc::clone(&sheet);
            async move { sheet.load().await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        sheet.close();
        let mail = Arc::clone(&running.mail);
        assert!(
            !running.wait(30, mail.accounts()).unwrap().is_empty(),
            "the owner still answers"
        );
        let _ = let_go.try_send(());
        let answer = running
            .wait(30, async { late.recv().await })
            .unwrap()
            .unwrap();
        assert_eq!(answer, None, "{mode:?}: the list was dropped");
        running.mail.close();
    }
}

#[test]
fn a_label_row_menu_offers_rename_nesting_color_and_delete() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = gmail(&mut running);
        let sheet = open_sheet(&mut running, account);
        create(&mut running, &sheet, "Menu Subject");
        let id = until_label(&mut running, account, "Menu Subject");
        let mail = Arc::clone(&running.mail);
        let menu = running
            .wait(30, async move {
                mail.row_menu(MailboxKey::Label { account, id }).await
            })
            .unwrap();
        let kinds: Vec<mailrs_ffi::MenuItemKind> = menu.iter().map(|i| i.id).collect();
        use mailrs_ffi::MenuItemKind as K;
        assert_eq!(kinds[0], K::MarkAllRead, "{mode:?}");
        for want in [K::Rename, K::NewInside, K::Color, K::DeleteLabel] {
            assert!(kinds.contains(&want), "{mode:?}: {want:?} in {kinds:?}");
        }
        assert!(
            menu.last().unwrap().destructive,
            "{mode:?}: Delete is last and marked"
        );
        assert!(
            menu.iter()
                .find(|i| i.id == K::Color)
                .unwrap()
                .choices
                .len()
                >= 9,
            "{mode:?}"
        );
    }
}
