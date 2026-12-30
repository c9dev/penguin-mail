//! Conversation scripts checked on the existing GTK test thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;

use super::{ConversationView, PATCH_SCRIPT, WebView};
use mailrs_client::open_thread::scripts::{DARK as DARK_SCRIPT, MENU as MENU_SCRIPT};
use mailrs_client::open_thread::{Drawing, OpenThread};
use mailrs_domain::{Memberships, MessageBody, MessageMeta, Target};

async fn evaluate(page: &WebView, script: &str) -> String {
    let answer = Rc::new(RefCell::new(None));
    let received = Rc::clone(&answer);
    page.eval(script, move |value| *received.borrow_mut() = Some(value));
    for _ in 0..200 {
        if let Some(value) = answer.borrow_mut().take() {
            return value.expect("the conversation script runs");
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    panic!("the conversation script did not finish");
}

pub(crate) async fn metadata_preserves_disclosures() {
    let history = r#"<details class="trimmed"><summary>Show trimmed content</summary>
<div style="height:1600px">Quoted history</div></details>"#;
    for body in [
        format!("<div class=\"body text\">{history}</div>"),
        format!(
            "<div class=\"body html\"><template shadowrootmode=\"open\">{history}</template></div>"
        ),
    ] {
        check_body(&body).await;
    }
}

async fn check_body(body: &str) {
    let page = WebView::reading("mailrs-patch-check", |request| request.refuse());
    let loaded = Rc::new(Cell::new(false));
    let ready = Rc::clone(&loaded);
    page.on_loaded(move || ready.set(true));
    let window = gtk::Window::builder()
        .default_width(500)
        .default_height(300)
        .child(&page.widget())
        .build();
    window.present();
    let article = format!(
        r#"<article id="m-read" class="message expanded unread">
<details><summary>Details</summary><p>Sender and recipients</p></details>
{body}</article>"#
    );
    page.load_html(&format!(
        "<!doctype html><html><body>{article}</body></html>"
    ));
    for _ in 0..200 {
        if loaded.get() {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    assert!(loaded.get(), "the disclosure fixture loads");
    assert_eq!(
        evaluate(
            &page,
            "var message = document.getElementById('m-read'); \
            message.querySelector('details').open = true; \
            (message.querySelector('.body').shadowRoot || message.querySelector('.body')).querySelector('details').open = true; \
            window.scrollTo(0, 500); window.beforeScroll = window.scrollY; \
            String(window.beforeScroll > 0)"
        )
        .await,
        "true",
        "the reader scrolls into expanded quoted history"
    );
    let read = article.replace(" expanded unread", " expanded");
    let patches = serde_json::to_string(&[("read", read)]).unwrap();
    let script = [PATCH_SCRIPT[0], &patches, PATCH_SCRIPT[1]].concat();
    assert_eq!(evaluate(&page, &script).await, "done");
    let state = evaluate(
        &page,
        "var message = document.getElementById('m-read'); \
        JSON.stringify([message.classList.contains('unread'), \
        message.querySelector('details').open, \
        (message.querySelector('.body').shadowRoot || message.querySelector('.body')).querySelector('details').open, \
        window.scrollY, window.beforeScroll])",
    )
    .await;
    let (unread, details, history, scroll, before): (bool, bool, bool, f64, f64) =
        serde_json::from_str(&state).unwrap();
    assert!(!unread, "the unread mark clears");
    assert!(details, "marking read keeps sender details open");
    assert!(history, "marking read keeps quoted history open");
    assert!(
        (scroll - before).abs() < 1.0,
        "the reading position stays: {before} -> {scroll}"
    );
    evaluate(&page, "var message = document.getElementById('m-read'); \
        message.querySelector('details').open = false; \
        (message.querySelector('.body').shadowRoot || message.querySelector('.body')).querySelector('details').open = false").await;
    let patches = serde_json::to_string(&[("read", article)]).unwrap();
    let script = [PATCH_SCRIPT[0], &patches, PATCH_SCRIPT[1]].concat();
    assert_eq!(evaluate(&page, &script).await, "done");
    let closed = evaluate(&page, "var message = document.getElementById('m-read'); \
        JSON.stringify([message.classList.contains('unread'), \
        message.querySelector('details').open, \
        (message.querySelector('.body').shadowRoot || message.querySelector('.body')).querySelector('details').open])").await;
    let state: (bool, bool, bool) = serde_json::from_str(&closed).unwrap();
    window.close();
    assert_eq!(
        state,
        (true, false, false),
        "refresh keeps disclosures closed"
    );
}

/// A dark page shows a sender's dark design when every word of it can be
/// read, and every other message in its light one. A light page never does.
pub(crate) async fn a_readable_dark_design_shows_on_a_dark_page() {
    // More style blocks than the page takes the time to turn on.
    let many = format!(
        "{}<p>Hello</p>",
        "<style>@media (prefers-color-scheme:dark){p{color:#eee}}</style>".repeat(201)
    );
    // Two of these are more text than one page takes the time to measure.
    let long = format!(
        "<style>@media (prefers-color-scheme:dark){{p{{color:#eee}}}}</style><p>{}</p>",
        "<b>a</b> ".repeat(12000)
    );
    let mail = [
        ("many", many.as_str()),
        // The card's own ground under a GTK theme is a mix like this one.
        (
            "mixed",
            "<style>@media (prefers-color-scheme:dark){.b{background:color-mix(in srgb,#fff 7%,#111)!important}\
             p{color:#eee!important}}</style><div class=\"b\" style=\"background:#fff\"><p style=\"color:#222\">Hi</p></div>",
        ),
        // A colour that cannot be measured is no reason to trust it.
        (
            "unread",
            "<style>@media (prefers-color-scheme:dark){.b{background:#111!important}p{color:oklch(0.2 0 0)!important}}\
             </style><div class=\"b\" style=\"background:#fff\"><p style=\"color:#222\">Your bill</p></div>",
        ),
        // A dark design that leaves nothing to read.
        (
            "gone",
            "<style>@media (prefers-color-scheme:dark){.b{display:none!important}}</style>\
             <div class=\"b\" style=\"background:#fff\"><p style=\"color:#222\">Your bill</p></div>",
        ),
        (
            "good",
            "<style>PAD.t{color:#222}@media (prefers-color-scheme:dark){body{background:#17191a!important}\
             .t{color:#eee!important}}</style><body bgcolor=\"#ffffff\"><p class=\"t\">Walks near you</p></body>",
        ),
        // Pale text over a white box the dark rules forgot.
        (
            "pale",
            "<style>@media (prefers-color-scheme:dark){.t{color:#eee!important}}</style>\
             <div style=\"background:#fff\"><p class=\"t\" style=\"color:#222\">Your permit</p></div>",
        ),
        // Dark text the dark rules forgot, on their dark ground.
        (
            "forgot",
            "<style>@media (prefers-color-scheme:dark){.b{background:#111!important}}</style>\
             <div class=\"b\" style=\"background:#fff\"><p style=\"color:#222\">Your bill</p></div>",
        ),
        // A preview line hidden in both designs is no loss.
        (
            "preview",
            "<style>@media (prefers-color-scheme:dark){.b{background:#111!important}.t{color:#eee!important}}</style>\
             <div class=\"b\" style=\"background:#fff\"><span style=\"display:none;color:#111\">Hidden</span>\
             <p class=\"t\" style=\"color:#222\">Seen</p></div>",
        ),
        // A dim link, as in Postmark's templates, can still be read.
        (
            "dim",
            "<style>@media (prefers-color-scheme:dark){.b{background:#333!important}p{color:#fff!important}}</style>\
             <div class=\"b\" style=\"background:#fff\"><p style=\"color:#222\">Welcome \
             <a style=\"color:#3869d4\">Start</a></p></div>",
        ),
        // The sender's colour for a button's words beats the page's for links.
        (
            "button",
            "<style>.b{background:#20503c;color:#fff}@media (prefers-color-scheme:dark){body{background:#17191a}\
             .b{background:#8fd3b2;color:#10241b}}</style><a class=\"b\" href=\"https://x.example\">See the walks</a>",
        ),
        (
            "light",
            "<div style=\"background:#fff\"><p style=\"color:#222\">Your receipt</p></div>",
        ),
        ("long", long.as_str()),
        ("longer", long.as_str()),
    ];
    let css = mailrs_client::render::HTML_BODY_CSS;
    let page_of = |scheme: &str| {
        let bodies: String = mail
            .iter()
            .map(|(id, html)| {
                let html = html.replace("PAD", &"i{x:y}".repeat(1600));
                let clean = mailrs_client::sanitize::sanitize_for_reading(&html, None);
                format!(
                    "<article class=\"message\" id=\"m-{id}\"><div class=\"body html\"><template \
                     shadowrootmode=\"open\"><style>{css}</style><div class=\"root\">{clean}</div></template></div></article>"
                )
            })
            .collect();
        format!(
            "<!doctype html><html><head><style>:root{{color-scheme:{scheme};--accent-text:#a8c8ff}}\
             .html{{background:#fff}}.html.dark{{background:#242427}}</style></head><body>{bodies}</body></html>"
        )
    };
    let shown = "JSON.stringify(Array.from(document.querySelectorAll('.body.html.dark'))\
                 .map(function(h){return h.parentElement.id.slice(2)}))";
    for (scheme, expected) in [
        (
            "dark",
            "[\"mixed\",\"good\",\"preview\",\"dim\",\"button\",\"longer\"]",
        ),
        ("light", "[]"),
    ] {
        let page = WebView::reading("mailrs-dark-check", |request| request.refuse());
        page.add_script(DARK_SCRIPT);
        let loaded = Rc::new(Cell::new(false));
        let ready = Rc::clone(&loaded);
        page.on_loaded(move || ready.set(true));
        let window = gtk::Window::builder().child(&page.widget()).build();
        window.present();
        page.load_html(&page_of(scheme));
        for _ in 0..200 {
            if loaded.get() {
                break;
            }
            gtk::glib::timeout_future(Duration::from_millis(50)).await;
        }
        assert!(loaded.get(), "the dark design fixture loads");
        assert_eq!(evaluate(&page, shown).await, expected, "{scheme}");
        if scheme == "dark" {
            // A refused one looks as the sender made it for a light page.
            let color = "getComputedStyle(document.querySelector('#m-pale .body').shadowRoot\
                         .querySelector('.t')).color";
            assert_eq!(evaluate(&page, color).await, "rgb(34, 34, 34)");
            let pad = "document.querySelector('#m-good .body').shadowRoot\
                       .querySelector('.root style').textContent.length > 9000";
            assert_eq!(evaluate(&page, pad).await, "true");
            // An article put in later is asked too.
            let fresh = page_of("dark");
            let start = fresh
                .find("<article class=\"message\" id=\"m-good\"")
                .expect("an article");
            let end =
                start + fresh[start..].find("</article>").expect("its end") + "</article>".len();
            let patches = serde_json::json!([["good", &fresh[start..end]]]).to_string();
            let patch = format!("{}{patches}{}", PATCH_SCRIPT[0], PATCH_SCRIPT[1]);
            // Forty of these are more CSS than the page measures at once.
            for _ in 0..40 {
                assert_eq!(evaluate(&page, &patch).await, "done");
            }
            assert_eq!(evaluate(&page, shown).await, expected, "after patches");
        }
        window.close();
    }
}

/// A refresh or a form in a page asks for nothing: only a clicked link
/// reaches the browser. The cleaner takes both out of a message, and this
/// holds when it misses one. WebView2 calls a form a script sends a click,
/// so it is the page's own policy that stops a form.
pub(crate) async fn a_page_goes_nowhere_without_a_click() {
    let page = WebView::reading("mailrs-refresh-check", |request| request.refuse());
    let asked = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&asked);
    page.on_navigate(move |uri| seen.borrow_mut().push(uri.to_string()));
    let window = gtk::Window::builder().child(&page.widget()).build();
    window.present();
    page.load_html(
        "<!doctype html><html><head>\
         <meta http-equiv=\"Content-Security-Policy\" content=\"form-action 'none'\">\
         <meta http-equiv=\"refresh\" content=\"0;url=https://refresh.example/\"></head><body>\
         <form id=\"f\" action=\"https://form.example/\"></form>\
         <a id=\"l\" href=\"https://link.example/\">go</a></body></html>",
    );
    gtk::glib::timeout_future(Duration::from_millis(1500)).await;
    evaluate(&page, "document.getElementById('f').submit(); 'ok'").await;
    gtk::glib::timeout_future(Duration::from_millis(500)).await;
    evaluate(&page, "document.getElementById('l').click(); 'ok'").await;
    for _ in 0..100 {
        if !asked.borrow().is_empty() {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    window.close();
    assert_eq!(*asked.borrow(), ["https://link.example/"]);
}

/// The menu button on each message asks for that message's menu through
/// the same `mailrs:menu/` link a right click uses.
pub(crate) async fn menu_button_asks_for_the_menu() {
    let page = WebView::reading("mailrs-menu-check", |request| request.refuse());
    page.add_script(MENU_SCRIPT);
    let asked = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&asked);
    page.on_navigate(move |uri| seen.borrow_mut().push(uri.to_string()));
    let loaded = Rc::new(Cell::new(false));
    let ready = Rc::clone(&loaded);
    page.on_loaded(move || ready.set(true));
    let window = gtk::Window::builder()
        .default_width(500)
        .default_height(300)
        .child(&page.widget())
        .build();
    window.present();
    page.load_html(
        "<!doctype html><html><body>\
         <article class=\"message collapsed\" id=\"m-old\"><button class=\"menu\" type=\"button\">x</button></article>\
         <article class=\"message expanded\" id=\"m-new\"><button class=\"menu\" type=\"button\">x</button></article>\
         </body></html>",
    );
    for _ in 0..200 {
        if loaded.get() {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    assert!(loaded.get(), "the menu button fixture loads");
    evaluate(
        &page,
        "document.querySelector('#m-old .menu').click(); 'ok'",
    )
    .await;
    for _ in 0..100 {
        if !asked.borrow().is_empty() {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    // A link in an open message's body asks for the link menu, with its
    // address, from a right click and from the Menu key on the focused link.
    evaluate(
        &page,
        "var host = document.createElement('div'); host.className = 'body html'; \
         document.getElementById('m-new').appendChild(host); \
         host.attachShadow({mode: 'open'}).innerHTML = \
         '<a id=\"l\" href=\"https://example.com/a?utm_source=x&amp;b=1\"><span>go</span></a>\
          <a id=\"empty-mail\" href=\"mailto:?subject=Hi\">blank</a>\
          <a id=\"bad-mail\" href=\"mailto:ann%0a@example.com\">bad</a>'; \
         host.shadowRoot.querySelector('#l span').dispatchEvent(new MouseEvent('contextmenu', \
         {bubbles: true, composed: true, cancelable: true, clientX: 5, clientY: 6})); 'ok'",
    )
    .await;
    evaluate(
        &page,
        "host = document.querySelector('#m-new .body'); \
         host.shadowRoot.getElementById('l').focus(); window.mailrsMenuKey(); 'ok'",
    )
    .await;
    for _ in 0..100 {
        if asked
            .borrow()
            .iter()
            .filter(|uri| uri.starts_with("mailrs:link/"))
            .count()
            == 2
        {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }

    // Selected text inside a shadow root suppresses our menu so WebKit's own
    // Copy menu stays available.
    let before_links = asked
        .borrow()
        .iter()
        .filter(|uri| uri.starts_with("mailrs:link/"))
        .count();
    let had_selection = evaluate(
        &page,
        "var span = document.querySelector('#m-new .body').shadowRoot.querySelector('#l span'); \
         var sel = window.getSelection(); sel.removeAllRanges(); \
         sel.setBaseAndExtent(span.firstChild, 0, span.firstChild, span.firstChild.length); \
         span.dispatchEvent(new MouseEvent('mousedown',{bubbles:true,cancelable:true,composed:true,button:2,clientX:5,clientY:6})); \
         var active = String(window.mailrsHasSelection([span, span.parentNode, span.getRootNode()])); \
         span.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,composed:true,clientX:5,clientY:6})); \
         sel.removeAllRanges(); active",
    )
    .await;
    assert_eq!(had_selection, "true", "shadow-root selection is detected");
    gtk::glib::timeout_future(Duration::from_millis(100)).await;
    assert_eq!(
        asked
            .borrow()
            .iter()
            .filter(|uri| uri.starts_with("mailrs:link/"))
            .count(),
        before_links,
        "pre-existing shadow-root selection keeps WebKit's own menu"
    );

    // WebKit on macOS selects the word or link between mousedown and
    // contextmenu. A selection created only after right-mousedown must be
    // cleared rather than blocking our link menu.
    let cleared_after = evaluate(
        &page,
        "var span = document.querySelector('#m-new .body').shadowRoot.querySelector('#l span'); \
         var sel = window.getSelection(); sel.removeAllRanges(); \
         span.dispatchEvent(new MouseEvent('mousedown',{bubbles:true,cancelable:true,composed:true,button:2,clientX:5,clientY:6})); \
         sel.setBaseAndExtent(span.firstChild, 0, span.firstChild, span.firstChild.length); \
         span.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,composed:true,clientX:5,clientY:6})); \
         String(window.mailrsHasSelection([span, span.parentNode, span.getRootNode()]))",
    )
    .await;
    for _ in 0..100 {
        if asked
            .borrow()
            .iter()
            .filter(|uri| uri.starts_with("mailrs:link/"))
            .count()
            > before_links
        {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    assert_eq!(
        cleared_after, "false",
        "auto-selection created after right-mousedown is cleared"
    );

    // Mail links carry the enclosing message id so Rust can validate them and
    // fall back to the message menu when they hold no usable address.
    let after_web_links = asked
        .borrow()
        .iter()
        .filter(|uri| uri.starts_with("mailrs:link/"))
        .count();
    evaluate(
        &page,
        "var root = document.querySelector('#m-new .body').shadowRoot; \
         root.getElementById('empty-mail').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,composed:true,clientX:7,clientY:8})); \
         root.getElementById('bad-mail').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,composed:true,clientX:9,clientY:10})); 'ok'",
    )
    .await;
    for _ in 0..100 {
        if asked
            .borrow()
            .iter()
            .filter(|uri| uri.starts_with("mailrs:link/"))
            .count()
            >= after_web_links + 2
        {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }

    // An IMAP-style message id containing slashes is percent-encoded in both
    // mailrs:menu/ and mailrs:link/ requests.
    let before_imap = asked.borrow().len();
    evaluate(
        &page,
        "var art = document.createElement('article'); \
         art.id = 'm-INBOX/1/2'; art.className = 'message expanded'; \
         var btn = document.createElement('button'); btn.className = 'menu'; art.appendChild(btn); \
         var body = document.createElement('div'); body.className = 'body html'; art.appendChild(body); \
         body.attachShadow({mode: 'open'}).innerHTML = '<a id=\"im\" href=\"https://example.com/\">imap</a>'; \
         document.body.appendChild(art); \
         btn.click(); \
         body.shadowRoot.getElementById('im').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,composed:true,clientX:11,clientY:12})); 'ok'",
    )
    .await;
    for _ in 0..100 {
        if asked.borrow().len() >= before_imap + 2 {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }

    window.close();
    let asked = asked.borrow();
    assert!(
        asked.iter().any(|uri| uri.starts_with("mailrs:menu/old/")),
        "the older message's button asks for its menu: {asked:?}"
    );
    assert!(
        asked
            .iter()
            .any(|uri| uri.starts_with("mailrs:menu/INBOX%2F1%2F2/")),
        "an IMAP message id is percent-encoded in mailrs:menu/: {asked:?}"
    );
    assert!(
        asked
            .iter()
            .any(|uri| uri.starts_with("mailrs:link/INBOX%2F1%2F2/11/12/")),
        "an IMAP message id is percent-encoded in mailrs:link/: {asked:?}"
    );
    assert!(
        asked
            .iter()
            .any(|uri| uri.starts_with("mailrs:link/new/7/8/")),
        "an empty mailto link passes its message id for Rust fallback: {asked:?}"
    );
    assert!(
        asked
            .iter()
            .any(|uri| uri.starts_with("mailrs:link/new/9/10/")),
        "a control-character mailto link passes its message id for Rust fallback: {asked:?}"
    );
    let address = "https%3A%2F%2Fexample.com%2Fa%3Futm_source%3Dx%26b%3D1";
    let web_links: Vec<_> = asked
        .iter()
        .filter(|uri| uri.starts_with("mailrs:link/new/") && uri.ends_with(address))
        .collect();
    assert!(
        web_links.len() == 3,
        "a body link asks for the link menu from pointer, key, and macOS auto-selection: {asked:?}"
    );
    assert!(
        web_links[0].starts_with("mailrs:link/new/5/6/"),
        "the right click opens at the pointer: {web_links:?}"
    );
}

/// Styles that keep the page's process busy for minutes. No `b` matches
/// the first part, so each one looks at every `b` before it.
pub(crate) fn endless() -> String {
    let rules: String = (2..30)
        .map(|n| format!("b:nth-last-child({n}n+1):not(b) ~ b{{color:red}}"))
        .collect();
    format!("<style>{rules}</style>{}", "<b>a</b>".repeat(19_000))
}

fn opened(thread_id: &str, html: Option<&str>) -> OpenThread {
    let id = format!("{thread_id}-m");
    let meta = MessageMeta {
        account_id: 1,
        id: id.clone(),
        thread_id: thread_id.to_string(),
        rfc822_msgid: None,
        from: None,
        to: Vec::new(),
        cc: Vec::new(),
        subject: String::new(),
        date: 0,
        snippet: String::new(),
        size: 0,
        has_attachments: false,
        held: Memberships::read(),
        roles: Vec::new(),
        list_unsubscribe: None,
        one_click: false,
    };
    let bodies = html.map(|html| (id, body_of(html))).into_iter().collect();
    let mut open = OpenThread::new(
        &Target::thread(1, thread_id),
        String::new(),
        vec![meta],
        bodies,
        Vec::new(),
    );
    open.take_cleaned(open.to_clean().clean());
    open
}

fn body_of(html: &str) -> MessageBody {
    MessageBody {
        html: Some(html.to_string()),
        ..MessageBody::default()
    }
}

fn on_page(view: &ConversationView) -> super::OnPage {
    view.on_page.borrow().clone().expect("a page is drawn")
}

/// Waits for the page to be parsed with this much of the design, then for
/// it to answer.
async fn drawn(view: &ConversationView, thread_id: &str, drawing: Drawing) {
    for _ in 0..400 {
        let there = view.read(|open| open.thread_id == thread_id && open.drawing() == drawing);
        if there == Some(true) && view.ready.get() == view.loads.get() {
            evaluate(&view.webview, super::watch::QUESTION).await;
            return;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    panic!("{thread_id} was not drawn {drawing:?}");
}

const STYLES: &str = "String(Array.from(document.querySelectorAll('.body.html'))\
     .reduce(function(n,b){return n+b.shadowRoot.querySelectorAll('style').length;},0))";

pub(crate) async fn a_page_that_hangs_is_drawn_without_its_styles() {
    let view = ConversationView::new(|_| {});
    let window = gtk::Window::builder()
        .default_width(700)
        .default_height(500)
        .child(&view.page)
        .build();
    window.present();
    let endless = endless();
    let ordinary = "<style>p{color:red}</style><p>Walks near you</p>";

    view.show(opened("plain", Some(ordinary)), false);
    drawn(&view, "plain", Drawing::AsSent).await;
    assert_eq!(evaluate(&view.webview, STYLES).await, "2");

    view.show(opened("hang", Some(&endless)), false);
    drawn(&view, "hang", Drawing::Unstyled).await;
    assert_eq!(evaluate(&view.webview, STYLES).await, "1", "the page's own");

    // Opened again it does not hang again.
    let loads = view.loads.get();
    view.show(opened("hang", Some(&endless)), false);
    drawn(&view, "hang", Drawing::Unstyled).await;
    assert_eq!(view.loads.get(), loads + 1);

    // Its body may come after the page, which is then patched.
    view.show(opened("late", None), false);
    drawn(&view, "late", Drawing::AsSent).await;
    view.change(|open| {
        let body = std::sync::Arc::new(body_of(&endless));
        open.take_bodies(vec![("late-m".to_string(), Ok(body))], Default::default());
        open.take_cleaned(open.to_clean().clean());
    });
    view.render(false);
    drawn(&view, "late", Drawing::Unstyled).await;

    // The one opened while a page hangs is not to blame.
    view.show(opened("left", Some(&endless)), false);
    gtk::glib::timeout_future(Duration::from_secs(2)).await;
    view.show(opened("next", Some(ordinary)), false);
    let from = std::time::Instant::now();
    drawn(&view, "next", Drawing::AsSent).await;
    assert_eq!(evaluate(&view.webview, STYLES).await, "2");
    assert!(from.elapsed() < Duration::from_secs(10));
    let mut blamed: Vec<_> = super::STUCK.with_borrow(|stuck| {
        let named = stuck.iter().map(|((_, id), most)| (id.clone(), *most));
        named.collect()
    });
    blamed.sort_by(|a, b| a.0.cmp(&b.0));
    let stuck = |id: &str| (id.to_string(), Drawing::Unstyled);
    // Edge draws the next page beside a stuck one, so nothing is ended there.
    match cfg!(windows) {
        true => assert_eq!(blamed, [stuck("hang"), stuck("late")]),
        false => assert_eq!(blamed, [stuck("hang"), stuck("late"), stuck("left")]),
    }

    // One that gets stuck with nothing left to drop is ended and left.
    view.show(opened("nothing", Some(ordinary)), false);
    drawn(&view, "nothing", Drawing::AsSent).await;
    view.change(|open| open.draw_at_most(Drawing::Nothing));
    view.on_page.borrow_mut().as_mut().unwrap().drawing = Drawing::Nothing;
    let (loads, asked) = (
        view.loads.get(),
        view.watch.borrow_mut().ask(on_page(&view)),
    );
    view.stuck(asked.expect("nothing is out"));
    for _ in 0..200 {
        if view.on_page.borrow().is_none() {
            break;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    assert!(view.on_page.borrow().is_none(), "its process is gone");
    gtk::glib::timeout_future(Duration::from_secs(1)).await;
    assert_eq!(view.loads.get(), loads);
    window.destroy();
}
