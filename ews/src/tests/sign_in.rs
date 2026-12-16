use crate::fake::{FakeServer, Options};
use crate::{Credentials, Endpoint, EwsError, Scheme, connect};

const PING: &str = "<soap:Envelope><soap:Body><GetFolder xmlns=\"m\"/></soap:Body></soap:Envelope>";

fn creds(opts: &Options) -> Credentials {
    Credentials {
        user_name: opts.login.into(),
        password: opts.password.into(),
    }
}

async fn serve(opts: Options) -> (FakeServer, Endpoint, Credentials) {
    let creds = creds(&opts);
    let fake = FakeServer::start(opts).await;
    fake.trust();
    fake.respond("GetFolder", "<answer/>");
    let endpoint = Endpoint::from_input(&fake.url()).unwrap();
    (fake, endpoint, creds)
}

#[tokio::test]
async fn signs_in_with_ntlm_and_channel_binding() {
    let (fake, endpoint, creds) = serve(Options::default()).await;
    let mut conn = connect(&endpoint, creds).await.unwrap();
    assert_eq!(conn.scheme(), Scheme::Ntlm);
    assert_eq!(conn.post(PING.into()).await.unwrap(), "<answer/>");
    assert_eq!(fake.logins(), 1);
}

#[tokio::test]
async fn signs_in_with_ntlm_when_the_server_sends_no_timestamp() {
    let (_, endpoint, creds) = serve(Options {
        timestamp: false,
        ..Options::default()
    })
    .await;
    assert!(connect(&endpoint, creds).await.is_ok());
}

#[tokio::test]
async fn signs_in_with_ntlm_inside_negotiate() {
    let (fake, endpoint, creds) = serve(Options {
        schemes: vec!["Negotiate"],
        ..Options::default()
    })
    .await;
    let conn = connect(&endpoint, creds).await.unwrap();
    assert_eq!(conn.scheme(), Scheme::NegotiateNtlm);
    assert_eq!(fake.logins(), 1);
}

#[tokio::test]
async fn ntlm_is_chosen_before_negotiate_and_basic() {
    let (_, endpoint, creds) = serve(Options {
        schemes: vec!["Negotiate", "Basic", "NTLM"],
        ..Options::default()
    })
    .await;
    assert_eq!(
        connect(&endpoint, creds).await.unwrap().scheme(),
        Scheme::Ntlm
    );
}

#[tokio::test]
async fn signs_in_with_basic_over_https() {
    let (_, endpoint, creds) = serve(Options {
        schemes: vec!["Basic"],
        login: "test",
        ..Options::default()
    })
    .await;
    let mut conn = connect(&endpoint, creds).await.unwrap();
    assert_eq!(conn.scheme(), Scheme::Basic);
    // Basic carries its header on every request.
    assert_eq!(conn.post(PING.into()).await.unwrap(), "<answer/>");
    assert_eq!(conn.post(PING.into()).await.unwrap(), "<answer/>");
}

#[tokio::test]
async fn refuses_basic_over_http() {
    let opts = Options {
        schemes: vec!["Basic"],
        tls: false,
        ..Options::default()
    };
    let creds = creds(&opts);
    let fake = FakeServer::start(opts).await;
    let endpoint = Endpoint::from_input(&fake.url()).unwrap();
    assert!(!endpoint.is_https());
    assert!(matches!(
        connect(&endpoint, creds).await,
        Err(EwsError::InsecureBasic)
    ));
}

#[tokio::test]
async fn a_wrong_password_is_unauthorized() {
    let (_, endpoint, mut creds) = serve(Options::default()).await;
    creds.password = "wrong".into();
    assert!(matches!(
        connect(&endpoint, creds).await,
        Err(EwsError::Unauthorized)
    ));
}

#[tokio::test]
async fn a_wrong_user_is_unauthorized() {
    let (_, endpoint, mut creds) = serve(Options::default()).await;
    creds.user_name = "OTHER\\test".into();
    assert!(matches!(
        connect(&endpoint, creds).await,
        Err(EwsError::Unauthorized)
    ));
}

#[tokio::test]
async fn a_dropped_connection_signs_in_again_once() {
    let (fake, endpoint, creds) = serve(Options::default()).await;
    let mut conn = connect(&endpoint, creds).await.unwrap();
    fake.close_after(1);
    assert_eq!(conn.post(PING.into()).await.unwrap(), "<answer/>");
    // The server closed after that answer; the next call signs in again.
    assert_eq!(conn.post(PING.into()).await.unwrap(), "<answer/>");
    assert_eq!(fake.logins(), 2);
    assert_eq!(fake.connections(), 2);
    assert_eq!(fake.requests_for("GetFolder").len(), 2);
}

#[tokio::test]
async fn a_401_on_a_later_call_signs_in_again_and_retries_once() {
    let (fake, endpoint, creds) = serve(Options::default()).await;
    let mut conn = connect(&endpoint, creds).await.unwrap();
    fake.unauthorize_next();
    assert_eq!(conn.post(PING.into()).await.unwrap(), "<answer/>");
    assert_eq!(fake.logins(), 2);
}

#[tokio::test]
async fn a_certificate_the_system_does_not_trust_comes_back_for_review() {
    let opts = Options::default();
    let creds = creds(&opts);
    let fake = FakeServer::start(opts).await;
    let endpoint = Endpoint::from_input(&fake.url()).unwrap();
    match connect(&endpoint, creds).await {
        Err(EwsError::Certificate(issue)) => {
            assert_eq!(issue.der, fake.cert());
        }
        other => panic!("expected a certificate issue, got {other:?}"),
    }
}

#[tokio::test]
async fn a_non_ascii_password_signs_in() {
    let (_, endpoint, creds) = serve(Options {
        password: "Pässwörd€",
        ..Options::default()
    })
    .await;
    assert_eq!(creds.password, "Pässwörd€");
    assert!(connect(&endpoint, creds).await.is_ok());
}

#[test]
fn endpoint_from_input_fills_the_ews_path() {
    let url = |input: &str| Endpoint::from_input(input).map(|e| e.url);
    assert_eq!(
        url("mail.example.com").unwrap(),
        "https://mail.example.com/EWS/Exchange.asmx"
    );
    assert_eq!(
        url("mail.example.com:444").unwrap(),
        "https://mail.example.com:444/EWS/Exchange.asmx"
    );
    assert_eq!(
        url("https://mail.example.com/").unwrap(),
        "https://mail.example.com/EWS/Exchange.asmx"
    );
    assert_eq!(
        url("https://mail.example.com/ews/exchange.asmx").unwrap(),
        "https://mail.example.com/ews/exchange.asmx"
    );
    assert_eq!(
        url("http://127.0.0.1:8080").unwrap(),
        "http://127.0.0.1:8080/EWS/Exchange.asmx"
    );
}

#[test]
fn endpoint_from_input_refuses_what_would_leak_the_password() {
    for input in [
        "http://mail.example.com/EWS/Exchange.asmx",
        "",
        "ftp://mail.example.com",
        "https://user:pass@mail.example.com",
    ] {
        assert!(
            matches!(Endpoint::from_input(input), Err(EwsError::BadUrl(_))),
            "{input}"
        );
    }
}

/// For other NTLM clients to try the fake server: `curl --ntlm` against the
/// URL this prints. Run by hand with `-- --ignored serve_for_other_clients
/// --nocapture`.
#[tokio::test]
#[ignore = "serves a fake Exchange for curl; run by hand"]
async fn serve_for_other_clients() {
    let mut opts = Options {
        strict: false,
        ..Options::default()
    };
    if let Ok(password) = std::env::var("EWS_FAKE_PASSWORD") {
        opts.password = Box::leak(password.into_boxed_str());
    }
    let fake = FakeServer::start(opts).await;
    fake.respond("GetFolder", "<answer/>");
    println!("FAKE {}", fake.url());
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
}

/// Signs in to a server this test did not write, to check our NTLM against
/// another implementation: `EWS_URL`, `EWS_USER` and `EWS_PASSWORD` name it.
#[tokio::test]
#[ignore = "needs a server named by EWS_URL, EWS_USER and EWS_PASSWORD"]
async fn sign_in_to_an_external_server() {
    let (Ok(url), Ok(user_name), Ok(password)) = (
        std::env::var("EWS_URL"),
        std::env::var("EWS_USER"),
        std::env::var("EWS_PASSWORD"),
    ) else {
        panic!("set EWS_URL, EWS_USER and EWS_PASSWORD");
    };
    let endpoint = Endpoint::from_input(&url).unwrap();
    let (host, port) = endpoint.host_port().unwrap();
    if std::env::var("EWS_TRUST_CERT").is_ok() {
        // Pin whatever certificate the server shows, as the person would.
        if let Err(EwsError::Certificate(issue)) = connect(
            &endpoint,
            Credentials {
                user_name: user_name.clone(),
                password: password.clone(),
            },
        )
        .await
        {
            mailrs_tls::add_pin(issue.pin());
            println!("pinned the certificate of {host}:{port}");
        }
    }
    let conn = connect(
        &endpoint,
        Credentials {
            user_name,
            password,
        },
    )
    .await;
    println!("RESULT {:?}", conn.as_ref().map(|c| c.scheme()));
    conn.unwrap();
}

#[tokio::test]
async fn every_post_states_its_length() {
    // The fake answers 411 to a POST without Content-Length, as IIS does.
    let (_, endpoint, creds) = serve(Options::default()).await;
    assert!(connect(&endpoint, creds).await.is_ok());
}
