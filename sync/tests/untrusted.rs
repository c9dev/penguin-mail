//! An IMAP account whose servers show a certificate from a root this
//! process does not trust, against Dovecot and an SMTP sink in Docker. The
//! first look fails with the certificate, the engine reads that as a state
//! that waits for the person, and once the certificates are accepted the
//! first sync and one send go through.
//!
//! Its own binary, because it trusts a different root from `dovecot.rs`,
//! and the environment belongs to the whole process.

use mailrs_discover::{Security, Server, UserName};
use mailrs_imap::{ImapClient, Login, SmtpClient};
use mailrs_store::{Db, accounts};
use mailrs_sync::{
    AccountServices, AccountSync, BackendError, DEFAULT_BODY_CACHE_BYTES, ImapSettings, SyncError,
};
use mailrs_testmail::{Certs, Dovecot, Mailpit, Profile, Submission};

const ADDRESS: &str = "me@example.test";

#[test]
fn an_account_syncs_and_sends_once_its_servers_certificates_are_accepted() {
    if mailrs_testmail::docker().is_none() {
        return;
    }
    let Some(certs) = Certs::make() else {
        return;
    };
    // SAFETY: this is the binary's only test, and no runtime or client has
    // started a thread yet, so nothing else reads the environment.
    unsafe { mailrs_testmail::trust(&certs.stranger()) };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(mailrs_sync::WORKER_STACK)
        .enable_all()
        .build()
        .expect("a runtime");
    let body = runtime.spawn(async move {
        let password = mailrs_testmail::password();
        let Some(dovecot) = Dovecot::start(&certs, Profile::Full, &password).await else {
            return;
        };
        let Some(sink) = Mailpit::start(&certs, Submission::Tls, ADDRESS, &password).await else {
            return;
        };
        run(&dovecot, &sink, &password).await;
    });
    runtime
        .block_on(body)
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic.into_panic()));
}

async fn run(dovecot: &Dovecot, sink: &Mailpit, password: &str) {
    let at = |port| Server {
        host: "localhost".to_string(),
        port,
        security: Security::Tls,
        user_name: UserName::Address,
    };
    let login = Login::new(ADDRESS, password);
    let services = || {
        AccountServices::imap(
            ImapClient::new(at(dovecot.imaps), login.clone()),
            SmtpClient::new(&at(sink.smtp), &login).expect("an SMTP client for the sink"),
            ImapSettings {
                address: ADDRESS.to_string(),
                provider_name: "Dovecot".to_string(),
                files_sent_mail: false,
                window_days: 30,
                all_folders: false,
            },
        )
    };
    let dir = tempfile::tempdir().expect("a temporary directory");
    let db = Db::open(&dir.path().join("mail.db")).expect("the store opens");
    let account_id = db
        .write(|c| Ok(accounts::insert_imap_account(c, ADDRESS, "Dovecot", 0)?.expect("a row")))
        .await
        .expect("the account row");
    let (events, _receiver) = async_channel::unbounded();
    let sync = AccountSync::new(account_id, services(), db.clone(), events)
        .with_limits(30, DEFAULT_BODY_CACHE_BYTES);

    // The first look is refused at the certificate, and says which.
    let Err(SyncError::Backend(BackendError::Certificate(issue))) = sync.incremental().await else {
        panic!("the first sync should stop at the certificate");
    };
    assert_eq!(issue.host, "localhost");
    assert_eq!(issue.port, dovecot.imaps);
    mailrs_tls::add_pin(issue.pin());

    // Accepted, the first sync runs. A send then stops at the sink's own
    // certificate, which the person accepts the same way.
    sync.incremental()
        .await
        .expect("the first sync after accepting");
    let message_id = "accepted-send@example.test";
    let outgoing = format!(
        "From: Me <{ADDRESS}>\r\nTo: Bo <bo@example.test>\r\nSubject: Hello\r\n\
         Date: {}\r\nMessage-ID: <{message_id}>\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\nBody\r\n",
        chrono::Utc::now().to_rfc2822()
    )
    .into_bytes();
    let Err(SyncError::Backend(BackendError::Certificate(smtp))) =
        sync.send(outgoing.clone(), None, None).await
    else {
        panic!("the sink shows its own certificate");
    };
    assert_eq!(smtp.port, sink.smtp);
    mailrs_tls::add_pin(smtp.pin());
    sync.send(outgoing, None, None)
        .await
        .expect("send after accepting");
    let caught = sink.find(message_id).await.expect("the sink has it");
    assert_eq!(caught.subject, "Hello");
}
