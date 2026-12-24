//! Starting a rule from one stored message: which message a selection
//! stands for, why some give none, and what the form shows about the
//! message it is based on. The body is never fetched.

use mailrs_domain::translate::gettext;

/// "Select one message to create a rule": a rule is made from one message.
pub fn selection(count: usize) -> Result<(), String> {
    match count > 1 {
        true => Err(gettext("Select one message to create a rule")),
        false => Ok(()),
    }
}

/// A drafted message is not mail anyone sent or received.
pub fn draft_line() -> String {
    gettext("Choose a received or sent message to create a rule")
}

pub fn gone_line() -> String {
    gettext("This message is no longer available")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_selected_ask_for_one() {
        assert_eq!(selection(1), Ok(()));
        assert_eq!(selection(0), Ok(()));
        assert_eq!(
            selection(2),
            Err("Select one message to create a rule".to_string())
        );
    }
}
