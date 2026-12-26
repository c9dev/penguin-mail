//! Conversation scripts checked on the existing GTK test thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;

use super::{PATCH_SCRIPT, WebView};
use mailrs_client::open_thread::scripts::MENU as MENU_SCRIPT;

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
