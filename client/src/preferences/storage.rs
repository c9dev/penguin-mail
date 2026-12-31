//! The Storage page: what takes up space on this computer, and the
//! question a shorter time asks first.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Result;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::{accounts, address_book, files as attached, space};

use crate::core::{Core, logo_dir};
use crate::settings::{nearest_window, window_choices};

/// What the page asks before a shorter time takes mail away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub body: String,
    pub confirm: String,
}

/// The question to ask before `after` days replace `before`, or `None`
/// when the new choice keeps as much or more.
pub fn shorter(before: i64, after: i64) -> Option<Question> {
    let reach = |days| mailrs_sync::window_reach(days).unwrap_or(i64::MAX);
    if reach(after) >= reach(before) {
        return None;
    }
    let choices = window_choices();
    let chosen = nearest_window(&choices, after) as usize;
    let named: [(&str, &str); 1] = [("window", &choices[chosen].1)];
    Some(Question {
        title: fill(&gettext("Keep only {window} of mail here?"), &named),
        body: gettext(
            "Older mail outside your inbox leaves this computer and stays on the server. Finding words in it, or opening it, will need the internet. POP3 mail, imported mail, drafts not saved to the server and mail waiting to go out are not touched.",
        ),
        confirm: keep(choices[chosen].0),
    })
}

/// The button that agrees. A whole string for each time a person can
/// shorten to, so each language words its own.
fn keep(days: i64) -> String {
    match days {
        14 => gettext("Keep 2 Weeks"),
        30 => gettext("Keep 30 Days"),
        90 => gettext("Keep 90 Days"),
        180 => gettext("Keep 6 Months"),
        365 => gettext("Keep 1 Year"),
        730 => gettext("Keep 2 Years"),
        _ => gettext("Keep 5 Years"),
    }
}

/// One account's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub email: String,
    pub bytes: u64,
}

/// What the page draws. The rows add up to `total`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub total: u64,
    pub accounts: Vec<Held>,
    /// What Clear removes: sender logos, contact photos and previews, the
    /// small pictures of the Attachments page among them.
    pub downloads: u64,
    pub other: u64,
}

/// Reads the sizes off the store's writer and the caller's thread.
/// `previews` is the frontend's folder of scratch copies.
pub async fn report(core: &Core, previews: PathBuf) -> Result<Report> {
    let (measured, listed, thumbs) = core
        .read(|c| {
            Ok((
                space::measure(c)?,
                accounts::list_accounts(c)?,
                attached::thumbs_size(c)?,
            ))
        })
        .await?;
    let photos = photos(core, false).await?;
    let held: Vec<Held> = listed
        .iter()
        .filter(|account| account.serves_mail())
        .filter_map(|account| {
            let size = measured
                .accounts
                .iter()
                .find(|size| size.account_id == account.id)?;
            Some(Held {
                email: account.email.clone(),
                bytes: size.bytes,
            })
        })
        .collect();
    let (store, photo_dir) = (
        core.store_path.clone(),
        core.contacts().photo_dir().to_path_buf(),
    );
    let folders = folders(core, previews);
    let total_of_store = measured.total;
    let (beside, downloads, kept) = blocking(core, move || {
        let listed: HashSet<&PathBuf> = photos.iter().collect();
        let downloads = folders
            .iter()
            .flat_map(|dir| files(dir))
            .map(|f| length(&f))
            .sum::<u64>()
            + photos.iter().map(|f| length(f)).sum::<u64>();
        // A photo only this computer has is not Clear's to remove.
        let kept = files(&photo_dir)
            .filter(|file| !listed.contains(file))
            .map(|file| length(&file))
            .sum::<u64>();
        (beside(&store), downloads, kept)
    })
    .await?;
    let mail: u64 = held.iter().map(|account| account.bytes).sum();
    let other = (total_of_store + beside).saturating_sub(mail + thumbs) + kept;
    let downloads = downloads + thumbs;
    Ok(Report {
        total: mail + downloads + other,
        accounts: held,
        downloads,
        other,
    })
}

/// Removes what the app can download again.
pub async fn clear(core: &Core, previews: PathBuf) -> Result<()> {
    core.write(attached::drop_thumbs).await?;
    let db = core.db.clone();
    if let Err(err) = core.call(async move { db.give_back().await }).await {
        tracing::warn!(error = %err, "could not give the cleared space back");
    }
    let photos = photos(core, true).await?;
    let folders = folders(core, previews);
    blocking(core, move || {
        for file in folders.iter().flat_map(|dir| files(dir)).chain(photos) {
            match std::fs::remove_file(&file) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(error = %err, "could not remove a downloaded file");
                }
                _ => {}
            }
        }
    })
    .await
}

/// The contact photos a server can give again. With `forget`, the address
/// book stops naming them, so the next refresh downloads them.
async fn photos(core: &Core, forget: bool) -> Result<Vec<PathBuf>> {
    let contacts = core.contacts();
    let listed = core.read(accounts::list_accounts).await?;
    let mut found = Vec::new();
    for account in listed {
        let id = account.id;
        // A book kept on this computer has no server to ask again.
        let asked = contacts.clone();
        if core
            .call(async move { asked.keeps_book_here(id).await })
            .await?
        {
            continue;
        }
        let names = match forget {
            true => {
                core.write(move |c| address_book::drop_photo_files(c, id))
                    .await?
            }
            false => core
                .read(move |c| address_book::downloaded_photos(c, id))
                .await?
                .into_iter()
                .map(|(_, file)| file)
                .collect(),
        };
        found.extend(
            names
                .into_iter()
                .map(|name| contacts.photo_dir().join(name)),
        );
    }
    Ok(found)
}

/// The folders Clear empties besides the contact photos.
fn folders(core: &Core, previews: PathBuf) -> [PathBuf; 2] {
    [logo_dir(core.demo_folder()), previews]
}

async fn blocking<T: Send + 'static>(
    core: &Core,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T> {
    core.call(async move { tokio::task::spawn_blocking(work).await })
        .await
}

fn files(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
}

fn length(file: &Path) -> u64 {
    std::fs::metadata(file).map_or(0, |found| found.len())
}

/// The write-ahead log and the safety copies beside the store.
fn beside(store: &Path) -> u64 {
    let (Some(dir), Some(name)) = (store.parent(), store.file_name()) else {
        return 0;
    };
    let name = name.to_string_lossy();
    files(dir)
        .filter(|file| {
            file.file_name().is_some_and(|other| {
                let other = other.to_string_lossy();
                other != name && other.starts_with(&*name)
            })
        })
        .map(|file| length(&file))
        .sum()
}

#[cfg(test)]
mod tests {
    use std::sync::PoisonError;

    use super::*;
    use crate::core::tests::DEMO;

    #[test]
    fn a_shorter_window_asks() {
        let asked = shorter(365, 30).expect("a question");
        assert_eq!(asked.title, "Keep only 30 days of mail here?");
        assert_eq!(asked.confirm, "Keep 30 Days");
    }

    #[test]
    fn a_longer_window_does_not_ask() {
        assert_eq!(shorter(30, 365), None);
        assert_eq!(shorter(365, 365), None);
        assert_eq!(shorter(365, mailrs_sync::ALL_MAIL), None);
    }

    #[test]
    fn all_mail_to_five_years_asks() {
        assert!(shorter(mailrs_sync::ALL_MAIL, 1825).is_some());
    }

    #[test]
    fn the_nearest_window_to_200_days_is_6_months() {
        let choices = window_choices();
        assert_eq!(choices[nearest_window(&choices, 200) as usize].0, 180);
    }

    #[test]
    fn clear_empties_the_downloads_and_leaves_the_mail() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let previews = tempfile::tempdir().unwrap();
        let logos = logo_dir(core.demo_folder());
        std::fs::create_dir_all(&logos).unwrap();
        std::fs::write(logos.join("logo"), [0; 40]).unwrap();
        std::fs::write(previews.path().join("page.pdf"), [0; 60]).unwrap();
        futures::executor::block_on(core.write(|c| {
            c.execute(
                "INSERT INTO attachments (account_id, message_id, part_id, filename, mime_type, \
                     size, attachment_id, thumb) \
                 SELECT account_id, id, 'small', 'a.png', 'image/png', 1, 'small', zeroblob(5000) \
                 FROM messages LIMIT 1",
                [],
            )?;
            Ok(())
        }))
        .unwrap();
        let before = futures::executor::block_on(report(&core, previews.path().into())).unwrap();
        assert!(before.downloads >= 5_100, "{}", before.downloads);

        futures::executor::block_on(clear(&core, previews.path().into())).unwrap();

        let after = futures::executor::block_on(report(&core, previews.path().into())).unwrap();
        assert_eq!(after.downloads, 0);
        let mail = |report: &Report| -> Vec<u64> {
            report.accounts.iter().map(|held| held.bytes).collect()
        };
        // The demo's accounts may still be downloading, so a size can grow.
        assert!(
            mail(&after)
                .iter()
                .zip(mail(&before))
                .all(|(now, was)| *now >= was),
            "{:?} from {:?}",
            mail(&after),
            mail(&before)
        );
        assert!(logos.is_dir() && previews.path().is_dir());
    }

    #[test]
    fn what_sits_beside_the_store_is_its_log_and_copies() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("mail.db", 7),
            ("mail.db-wal", 3),
            ("mail.db.before-88", 5),
            ("other", 9),
        ] {
            std::fs::write(dir.path().join(name), vec![0; bytes]).unwrap();
        }
        assert_eq!(beside(&dir.path().join("mail.db")), 8);
    }
}
