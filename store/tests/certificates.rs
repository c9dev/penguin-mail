use mailrs_store::certificates::{self, Saved};
use mailrs_store::{accounts, open_in_memory};

fn pin(host: &str, sha256: &str) -> Saved {
    Saved {
        host: host.into(),
        port: 993,
        sha256: sha256.into(),
    }
}

#[test]
fn an_accepted_certificate_comes_back_and_a_new_one_replaces_it() {
    let conn = open_in_memory().unwrap();
    let id = accounts::insert_imap_account(&conn, "dana@mynet.test", "Mynet", 0)
        .unwrap()
        .unwrap();
    certificates::save(&conn, id, &pin("mail.mynet.test", &"a".repeat(64))).unwrap();
    certificates::save(&conn, id, &pin("mail.mynet.test", &"b".repeat(64))).unwrap();
    certificates::save(&conn, id, &pin("smtp.mynet.test", &"c".repeat(64))).unwrap();
    let mut kept = certificates::all(&conn).unwrap();
    kept.sort_by(|a, b| a.1.host.cmp(&b.1.host));
    assert_eq!(
        kept,
        vec![
            (id, pin("mail.mynet.test", &"b".repeat(64))),
            (id, pin("smtp.mynet.test", &"c".repeat(64))),
        ]
    );
}

#[test]
fn removing_the_account_removes_its_certificates() {
    let conn = open_in_memory().unwrap();
    let id = accounts::insert_imap_account(&conn, "dana@mynet.test", "Mynet", 0)
        .unwrap()
        .unwrap();
    certificates::save(&conn, id, &pin("mail.mynet.test", &"a".repeat(64))).unwrap();
    accounts::delete_account(&conn, id).unwrap();
    assert!(certificates::all(&conn).unwrap().is_empty());
}
