//! What a body read leaves on its message: the checks the account's own
//! server's headers gave, kept after the body is evicted.

use mailrs_domain::security::{Dkim, Level, Security};
use mailrs_domain::{Address, ThreadSummary};
use mailrs_store::{bodies, threads};

use super::harness;
use crate::fake::meta;
use crate::now_millis;

macro_rules! mail_file {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../mime/tests/fixtures/security/",
            $name,
            ".eml"
        ))
        .to_vec()
    };
}

#[tokio::test]
async fn a_body_read_leaves_the_checks_on_its_thread_row_and_eviction_keeps_them() {
    let h = harness().await;
    for (id, raw) in [
        ("good", mail_file!("gmail-external")),
        ("bad", mail_file!("failed")),
    ] {
        let mut m = meta(id, &format!("t-{id}"), now_millis(), &["INBOX"]);
        m.from = Some(Address {
            name: Some("Bank".into()),
            email: "alerts@bank.example".into(),
        });
        h.fake.seed(m);
        h.fake.with(|s| {
            s.raws.insert(id.into(), raw);
        });
        h.sync.ensure_thread(&format!("t-{id}")).await.unwrap();
    }
    let row = |thread: &'static str| {
        let account = h.account_id;
        let db = h.db.clone();
        async move {
            db.read(move |c| threads::get_thread(c, account, thread))
                .await
                .unwrap()
                .map(|t: ThreadSummary| t.security)
                .unwrap()
        }
    };
    assert_eq!(row("t-good").await, None, "nothing is judged before a read");
    h.sync.body("good").await.unwrap();
    h.sync.body("bad").await.unwrap();
    let good = row("t-good").await.expect("read");
    assert_eq!(
        good,
        Security {
            tls: Some(true),
            dkim: Some(Dkim::Aligned),
            spf: Some(true),
            dmarc: Some(true)
        }
    );
    assert_eq!(good.level(), Some(Level::Full));
    assert_eq!(
        row("t-bad").await.and_then(Security::level),
        Some(Level::Warning)
    );
    let db = h.db.clone();
    db.write(|c| bodies::evict_bodies(c, 0)).await.unwrap();
    assert_eq!(row("t-good").await, Some(good));
}
