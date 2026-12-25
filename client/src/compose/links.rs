//! Add a Link in the composer: the address a typed one stands for, and the
//! words the link shows. Both front ends ask here, so a bare host or email
//! address becomes the same link on Linux and on the Mac.

/// A link to put in the body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewLink {
    /// What the link opens.
    pub address: String,
    /// What the body shows for it.
    pub words: String,
}

/// The link the writer asked for with `words` and `typed`, or none when no
/// address was typed. An address with no scheme becomes a web address, or a
/// mail address when it holds `@`. No words show the address itself.
pub fn new_link(words: &str, typed: &str) -> Option<NewLink> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    let address = match typed.contains(':') || typed.starts_with("//") {
        true => typed.to_string(),
        false if typed.contains('@') => format!("mailto:{typed}"),
        false => format!("https://{typed}"),
    };
    let words = match words.trim() {
        "" => address.clone(),
        shown => shown.to_string(),
    };
    Some(NewLink { address, words })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_address_gets_its_scheme() {
        let web = new_link("our site", "example.com").unwrap();
        assert_eq!(web.address, "https://example.com");
        assert_eq!(web.words, "our site");
        let mail = new_link("", "ann@example.com").unwrap();
        assert_eq!(mail.address, "mailto:ann@example.com");
        assert_eq!(
            mail.words, "mailto:ann@example.com",
            "no words show the address"
        );
        let kept = new_link(" Docs ", " https://example.com/docs ").unwrap();
        assert_eq!(kept.address, "https://example.com/docs");
        assert_eq!(kept.words, "Docs");
        assert_eq!(
            new_link("x", "//cdn.example.com").unwrap().address,
            "//cdn.example.com"
        );
    }

    #[test]
    fn no_address_makes_no_link() {
        assert_eq!(new_link("words", "   "), None);
    }
}
