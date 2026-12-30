//! The scripts a message page runs, and the requests it makes of its
//! window, for every window that shows one.
//!
//! [`MENU`] asks for the menu of the message under the pointer, and of a
//! web or mail link inside an open message's body, by clicking a link of
//! the `mailrs:` scheme the window already intercepts. [`request`] reads
//! that link. [`LINK_PREVIEW`] tells the window which link the pointer or
//! the focus is on, and shows what the window answers. [`DARK`] turns on a
//! sender's own dark design on a dark page.

use crate::open_thread::links::unescape;

/// On a dark page, turns on the dark design a sender put in the message,
/// which the cleaner left in style blocks of its own, off. It stays on only
/// when every word can be read: some senders turn their text pale and
/// leave the white boxes behind it. Then the message keeps its light
/// design, as one without a dark design does. No colour is changed.
///
/// The app draws the page and knows its scheme, which the engine's own
/// `prefers-color-scheme` may not match, so the page's is asked. It runs
/// when the page is parsed and on each article put in later.
pub const DARK: &str = r#"(function () {
  // Words a dark design forgot sit near 1:1. A dim link the sender chose,
  // such as Postmark's blue on grey at 2.5:1, is theirs to keep.
  var LEAST = 2;
  // Larger mail than this stays light: style blocks, their length and each
  // piece of text cost time, and hostile mail has no end of them. The last
  // two are for the messages on the page together. One that is replaced
  // takes its share with it.
  var STYLES = 200, CSS = 300000, TEXTS = 20000;
  // NaN for a colour written another way, which no contrast can pass.
  function rgba(color) {
    var m = /^rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?\)$/.exec(color), full = 1;
    if (!m) {
      m = /^color\(srgb ([-\d.e]+) ([-\d.e]+) ([-\d.e]+)(?: \/ ([\d.e-]+))?\)$/.exec(color);
      full = 255;
    }
    return m ? [m[1] * full, m[2] * full, m[3] * full, m[4] === undefined ? 1 : +m[4]] : [NaN, NaN, NaN, 1];
  }
  function over(top, under) {
    return [0, 1, 2].map(function (i) {
      return top[i] * top[3] + under[i] * (1 - top[3]);
    }).concat(1);
  }
  function light(c) {
    var l = c.slice(0, 3).map(function (v) {
      v /= 255;
      return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    });
    return 0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2];
  }
  // The colour behind the text of `node`, null when a picture is there,
  // or 'hidden' when the text does not show.
  function behind(node, seen) {
    if (seen.has(node)) return seen.get(node);
    var style = getComputedStyle(node), own = rgba(style.backgroundColor), answer = null;
    // The page itself is hidden for a moment while it loads.
    var hidden = node.getRootNode() !== document && (style.display === 'none' ||
      style.visibility !== 'visible' || +style.opacity === 0 || parseFloat(style.fontSize) < 3);
    if (!hidden && style.backgroundImage === 'none') {
      var up = node.parentElement || (node.getRootNode().host);
      if (own[3] === 1) {
        answer = up && behind(up, seen) === 'hidden' ? 'hidden' : own;
      } else if (up) {
        var under = behind(up, seen);
        answer = under && under !== 'hidden' ? over(own, under) : under;
      } else {
        answer = over(own, [255, 255, 255, 1]);
      }
    } else if (hidden) {
      answer = 'hidden';
    }
    seen.set(node, answer);
    return answer;
  }
  // The contrast of each piece of text, null over a picture and undefined
  // where the text does not show.
  function contrasts(texts) {
    var seen = new Map();
    return texts.map(function (text) {
      var ground = behind(text.parentElement, seen);
      var ink = rgba(getComputedStyle(text.parentElement).color);
      if (ground === 'hidden') return undefined;
      if (!ground) return null;
      var a = light(over(ink, ground)), b = light(ground);
      return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    });
  }
  function shows(contrast) { return contrast !== undefined; }
  function turn(host, dark, light, on) {
    dark.forEach(function (s) { s.media = on ? 'screen' : 'not all'; });
    light.forEach(function (s) { s.media = on ? 'not screen' : 'all'; });
    host.classList.toggle('dark', on);
    host.style.removeProperty('--ground');
  }
  window.mailrsDark = function (scope) {
    if (getComputedStyle(document.documentElement).colorScheme !== 'dark') return;
    // The newest message is the last, and the one to spend on first.
    Array.from(scope.querySelectorAll('.body.html:not(.dark)')).reverse().forEach(function (host) {
      try { show(host); } catch (_) {}
    });
  };
  function show(host) {
    var root = host.shadowRoot;
    if (!root) return;
    var dark = Array.from(root.querySelectorAll('style[media^="(prefers-color-scheme:dark)"]'));
    var light = Array.from(root.querySelectorAll('style[media$="(prefers-color-scheme:light)"]'));
    var styles = root.querySelectorAll('style'), css = 0;
    if (!dark.length || styles.length > STYLES) return;
    styles.forEach(function (s) { css += s.textContent.length; });
    var cssLeft = CSS, textsLeft = TEXTS;
    document.querySelectorAll('.body.html').forEach(function (other) {
      if (other === host || !other.mailrsCost) return;
      cssLeft -= other.mailrsCost.css;
      textsLeft -= other.mailrsCost.texts;
    });
    if (css > cssLeft) return;
    var texts = [], walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      var text = walk.currentNode;
      if (text.data.trim() && text.parentElement && !/^(style|title)$/i.test(text.parentElement.tagName)) {
        texts.push(text);
        if (texts.length > textsLeft) return;
      }
    }
    host.mailrsCost = { css: css, texts: texts.length };
    var before = contrasts(texts);
    turn(host, dark, light, true);
    var after = contrasts(texts);
    var lost = after.some(function (now, i) {
      // Words as faint in the light design are no loss.
      return now != null && !(now >= LEAST) && !(before[i] < LEAST);
    }) || (before.some(shows) && !after.some(shows));
    if (lost) {
      turn(host, dark, light, false);
      return;
    }
    // The sender's own ground runs to the card's edge.
    var body = root.querySelector('.mailrs-body');
    var ground = body && rgba(getComputedStyle(body).backgroundColor);
    if (ground && ground[3] === 1) host.style.setProperty('--ground', getComputedStyle(body).backgroundColor);
  }
  window.mailrsDark(document);
})()"#;

/// The one script the page carries of its own accord. WebKit injects it
/// after each load, so it outlives the redraws a thread goes through.
///
/// It exists because the app cannot tell which message the pointer is
/// over: WebKit's own `context-menu` signal arrives with a hit test and no
/// way to run JavaScript, and the message bodies sit inside shadow roots
/// where the signal's node says little. The script reads the message under
/// the pointer and asks for its menu through the `mailrs:` scheme the app
/// already intercepts, by clicking a link the way the page's own links are
/// clicked.
///
/// The `.menu` button on each message's header asks the same way. A web or
/// mail link in an open message's body asks for its own menu through
/// `mailrs:link/`, at the pointer, or at the focused link for the Menu key.
///
/// A right click over selected words keeps WebKit's own menu, so Copy
/// still works on a quotation the reader picked out. On macOS, WKWebView
/// selects the word or link under the pointer between `mousedown` and
/// `contextmenu`; recording whether text was already selected on press
/// allows the script to clear that automatic selection and open our menu
/// instead.
pub const MENU: &str = r#"(function () {
  var asked = 0;
  var ask = function (article, x, y) {
    var id = encodeURIComponent(article.id.substring(2));
    var link = document.createElement('a');
    link.href = 'mailrs:menu/' + id + '/' + Math.round(x) + '/' + Math.round(y) +
      '/' + (++asked);
    document.body.appendChild(link);
    link.click();
    link.remove();
  };
  var rangeNonEmpty = function (ranges) {
    return Boolean(
      ranges && ranges.length &&
      (ranges[0].startContainer !== ranges[0].endContainer ||
       ranges[0].startOffset !== ranges[0].endOffset)
    );
  };
  var hasSelection = function (path) {
    var sel = window.getSelection && window.getSelection();
    if (sel && (String(sel) || sel.type === 'Range' || sel.isCollapsed === false)) return true;
    if (!path) return false;
    for (var i = 0; i < path.length; i++) {
      var node = path[i];
      if (!(node instanceof ShadowRoot)) continue;
      if (node.getSelection && String(node.getSelection())) return true;
      if (sel && typeof sel.getComposedRanges === 'function') {
        try {
          if (rangeNonEmpty(sel.getComposedRanges({ shadowRoots: [node] }))) return true;
        } catch (_) {}
        try {
          if (rangeNonEmpty(sel.getComposedRanges(node))) return true;
        } catch (_) {}
      }
    }
    return false;
  };
  var clearSelection = function (path) {
    var sel = window.getSelection && window.getSelection();
    if (sel && sel.removeAllRanges) sel.removeAllRanges();
    if (!path) return;
    for (var i = 0; i < path.length; i++) {
      var node = path[i];
      if (node instanceof ShadowRoot && node.getSelection) {
        var shadowSel = node.getSelection();
        if (shadowSel && shadowSel.removeAllRanges) shadowSel.removeAllRanges();
      }
    }
  };
  var selectedAtPress = null;
  document.addEventListener('mousedown', function (event) {
    var menuPress = event.button === 2 || (event.button === 0 && event.ctrlKey);
    selectedAtPress = menuPress ? hasSelection(event.composedPath()) : null;
  }, true);
  document.addEventListener('keydown', function () { selectedAtPress = null; }, true);
  window.addEventListener('blur', function () { selectedAtPress = null; });
  var hasUserSelection = function (path) {
    var before = selectedAtPress;
    selectedAtPress = null;
    if (!hasSelection(path)) return false;
    if (before !== false) return true;
    clearSelection(path);
    return false;
  };
  // Exposed for the WebKit checks in checks.rs.
  window.mailrsHasSelection = hasSelection;
  var messageAt = function (node) {
    return node && node.closest ? node.closest('.message') : null;
  };
  var supportedLink = function (link) {
    return Boolean(link && link.href && /^(https?|mailto):/i.test(link.href.trim()));
  };
  var expandedArticle = function (node) {
    if (!(node instanceof Element) || node.getRootNode() !== document ||
        !node.classList.contains('body')) {
      return null;
    }
    return node.closest ? node.closest('.message.expanded') : null;
  };
  // A web or mail link inside an open message's body, paired with its article
  // so Rust can fall back to the message menu if the href is unusable. Walking
  // composedPath() crosses shadow roots and handles text nodes.
  var bodyLinkIn = function (path) {
    var link = null;
    for (var i = 0; i < path.length; i++) {
      var node = path[i];
      if (!link && node instanceof HTMLAnchorElement && node.hasAttribute('href')) {
        link = node;
      }
      var article = expandedArticle(node);
      if (article) return supportedLink(link) ? { link: link, article: article } : null;
    }
    return null;
  };
  var bodyLink = function (node) {
    var link = node && node.closest ? node.closest('a[href]') : null;
    if (!supportedLink(link)) return null;
    var root = link.getRootNode();
    var host = root instanceof ShadowRoot ? root.host : link;
    var body = host.closest && host.closest('.message.expanded .body');
    var article = body ? messageAt(body) : null;
    return article ? { link: link, article: article } : null;
  };
  var clamp = function (value, max) {
    return Math.max(0, Math.min(value, max));
  };
  var askLink = function (article, link, x, y) {
    var id = encodeURIComponent(article.id.substring(2));
    var anchor = document.createElement('a');
    anchor.href = 'mailrs:link/' + id + '/' + Math.round(x) + '/' + Math.round(y) + '/' +
      (++asked) + '/' + encodeURIComponent(link.href);
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
  };
  document.addEventListener('contextmenu', function (event) {
    var path = event.composedPath();
    if (hasUserSelection(path)) return;
    var target = bodyLinkIn(path);
    if (target) {
      event.preventDefault();
      askLink(target.article, target.link, event.clientX, event.clientY);
      return;
    }
    var article = messageAt(event.target);
    if (!article) return;
    event.preventDefault();
    ask(article, event.clientX, event.clientY);
  }, true);
  // The visible button opens the menu at itself, below its right edge:
  // it sits at the right of the header, so the menu opens leftwards.
  document.addEventListener('click', function (event) {
    var button = event.target.closest && event.target.closest('.message .menu');
    if (!button) return;
    event.preventDefault();
    var box = button.getBoundingClientRect();
    ask(messageAt(button), box.right, box.bottom + 2);
  });
  window.mailrsMenuKey = function () {
    var active = document.activeElement;
    while (active && active.shadowRoot && active.shadowRoot.activeElement) {
      active = active.shadowRoot.activeElement;
    }
    var target = bodyLink(active);
    if (target) {
      var at = target.link.getBoundingClientRect();
      if (at.width !== 0 || at.height !== 0) {
        var offscreen = at.top < 0 || at.left < 0 ||
          at.bottom > window.innerHeight || at.right > window.innerWidth;
        if (offscreen && target.link.scrollIntoView) {
          target.link.scrollIntoView({ block: 'nearest', inline: 'nearest' });
          at = target.link.getBoundingClientRect();
        }
        var x = clamp(at.left, window.innerWidth || at.left);
        var y = clamp(at.bottom + 2, window.innerHeight || (at.bottom + 2));
        askLink(target.article, target.link, x, y);
        return;
      }
    }
    var article = messageAt(document.activeElement) ||
      document.querySelector('.message.expanded');
    if (!article) return;
    var box = article.getBoundingClientRect();
    ask(article, box.left + 16, box.top + 16);
  };
})()"#;

/// Asks the page for the menu of the message holding the focus, as the Menu
/// key or Shift+F10 does. The window sends the keys here instead of letting
/// the page see them.
pub const MENU_KEY: &str = "window.mailrsMenuKey && window.mailrsMenuKey()";

/// Shows a hovered or focused link's destination at the foot of the page,
/// with the window's warning when the link looks unsafe. The window hears
/// of a link through the `mailrsLink` script message.
pub const LINK_PREVIEW: &str = include_str!("link_preview.js");

/// What the page asked its window for.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// The menu of a message, at a point of the page.
    Menu { message_id: String, x: f64, y: f64 },
    /// The menu of a link in a message's body, at a point.
    Link {
        message_id: String,
        href: String,
        x: f64,
        y: f64,
    },
}

/// The request a `mailrs:menu/` or `mailrs:link/` address makes, or none
/// for any other address.
pub fn request(uri: &str) -> Option<Request> {
    if let Some(rest) = uri.strip_prefix("mailrs:menu/") {
        let (message_id, x, y) = parse_menu_uri(rest)?;
        return Some(Request::Menu { message_id, x, y });
    }
    let (message_id, href, x, y) = parse_link_uri(uri.strip_prefix("mailrs:link/")?)?;
    Some(Request::Link {
        message_id,
        href,
        x,
        y,
    })
}

fn unescape_utf8(raw: &str) -> Option<String> {
    unescape(raw)
}

fn parse_menu_uri(rest: &str) -> Option<(String, f64, f64)> {
    let mut parts = rest.split('/');
    let (id, x, y) = (parts.next()?, parts.next()?, parts.next()?);
    let message_id = unescape_utf8(id).filter(|id| !id.is_empty())?;
    let (x, y) = (x.parse().ok()?, y.parse().ok()?);
    Some((message_id, x, y))
}

fn parse_link_uri(rest: &str) -> Option<(String, String, f64, f64)> {
    let mut parts = rest.splitn(5, '/');
    let (id, x, y, _, href) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    let message_id = unescape_utf8(id).filter(|id| !id.is_empty())?;
    let (x, y) = (x.parse().ok()?, y.parse().ok()?);
    let href = unescape_utf8(href)?;
    Some((message_id, href, x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_and_link_uris_decode_imap_pop3_and_microsoft_ids() {
        for (id, encoded) in [
            ("INBOX/1001/42", "INBOX%2F1001%2F42"),
            ("Work/Clients/1007/1", "Work%2FClients%2F1007%2F1"),
            ("\u{160}ablony/1008/1", "%C5%A0ablony%2F1008%2F1"),
            ("pop3/uidl-1/0", "pop3%2Fuidl-1%2F0"),
            ("AAMkAGI2==", "AAMkAGI2%3D%3D"),
        ] {
            assert_eq!(
                parse_menu_uri(&format!("{encoded}/10/20/1")),
                Some((id.to_string(), 10.0, 20.0))
            );
            assert_eq!(
                parse_link_uri(&format!("{encoded}/10/20/2/https%3A%2F%2Fexample.com")),
                Some((
                    id.to_string(),
                    "https://example.com".to_string(),
                    10.0,
                    20.0
                ))
            );
        }
        assert!(parse_menu_uri("%FF/10/20/1").is_none());
        assert!(parse_link_uri("new/10/20/1/%FF").is_none());
    }

    #[test]
    fn a_page_request_is_read_from_its_address() {
        assert_eq!(
            request("mailrs:menu/m1/5/6/1"),
            Some(Request::Menu {
                message_id: "m1".into(),
                x: 5.0,
                y: 6.0
            })
        );
        assert!(request("mailrs:toggle/m1").is_none());
        assert!(request("https://example.com").is_none());
    }
}
