//! The find bar's counting: where a search stands among the matches, how
//! the bar words it, and whether a query asks for its capitals.
//!
//! The web engine does the finding. WebKit counts the matches but never
//! says which one it highlighted, so the bar counts the steps itself; this
//! keeps the query, the place among the matches, and the words the count
//! reads, for every frontend.

use mailrs_domain::translate::{fill_plural, gettext};

/// Where a search stands: the query, how many matches the page holds,
/// and which one is highlighted.
#[derive(Default)]
pub struct Place {
    pub query: String,
    pub matches: usize,
    /// 1 to `matches`, and 0 until the engine has found something.
    pub at: usize,
}

impl Place {
    /// Starts over on `query`, before WebKit has answered.
    pub fn start(&mut self, query: &str) {
        self.query = query.to_string();
        self.matches = 0;
        self.at = 0;
    }

    /// The engine highlighted a match. It says nothing about which one, so
    /// this only settles the first: every later one was stepped to.
    pub fn found(&mut self) {
        self.matches = self.matches.max(1);
        self.at = self.at.max(1);
    }

    /// WebKit counted the matches on the page.
    pub fn counted(&mut self, matches: usize) {
        self.matches = matches;
        self.at = match matches {
            0 => 0,
            _ => self.at.clamp(1, matches),
        };
    }

    /// WebKit found nothing.
    pub fn missed(&mut self) {
        self.matches = 0;
        self.at = 0;
    }

    /// Moves to the next match, or the previous one, wrapping at the ends
    /// the way WebKit's own search does.
    pub fn step(&mut self, forward: bool) {
        if self.matches == 0 {
            return;
        }
        self.at = match forward {
            true => self.at % self.matches + 1,
            false => match self.at {
                0 | 1 => self.matches,
                at => at - 1,
            },
        };
    }

    /// What the bar says beside the entry.
    pub fn label(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        if self.matches == 0 {
            return gettext("No matches");
        }
        let values = [
            ("position", self.at.to_string()),
            ("total", self.matches.to_string()),
        ];
        let values: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
        fill_plural(
            "{position} of {total} match",
            "{position} of {total} matches",
            self.matches,
            &values,
        )
    }
}

/// Whether the query asks for the capitals it carries. Every editor reads
/// a lower-case query as either case and a capital as a capital, and
/// nobody has to be told.
pub fn case_sensitive(query: &str) -> bool {
    query.chars().any(char::is_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn searched(query: &str, matches: usize) -> Place {
        let mut place = Place::default();
        place.start(query);
        place.found();
        place.counted(matches);
        place
    }

    #[test]
    fn a_capital_in_the_query_asks_for_that_capital() {
        assert!(!case_sensitive("receipt"));
        assert!(!case_sensitive("€12 rue"));
        assert!(case_sensitive("Receipt"));
        assert!(case_sensitive("iPad"));
        assert!(case_sensitive("Água"));
    }

    #[test]
    fn the_count_says_which_match_of_how_many() {
        assert_eq!(searched("rent", 12).label(), "1 of 12 matches");
        assert_eq!(searched("rent", 1).label(), "1 of 1 match");
        assert_eq!(searched("rent", 0).label(), "No matches");
        assert_eq!(Place::default().label(), "");
    }

    #[test]
    fn the_matches_wrap_around_at_both_ends() {
        let mut place = searched("rent", 3);
        place.step(true);
        place.step(true);
        assert_eq!(place.label(), "3 of 3 matches");
        place.step(true);
        assert_eq!(place.label(), "1 of 3 matches");
        place.step(false);
        assert_eq!(place.label(), "3 of 3 matches");
    }

    #[test]
    fn a_page_with_nothing_to_find_stays_where_it_is() {
        let mut place = Place::default();
        place.start("rent");
        place.missed();
        place.step(true);
        assert_eq!(place.label(), "No matches");
    }

    #[test]
    fn a_shorter_page_keeps_the_place_inside_it() {
        let mut place = searched("rent", 9);
        place.step(true);
        place.step(true);
        place.counted(2);
        assert_eq!(place.label(), "2 of 2 matches");
    }
}
