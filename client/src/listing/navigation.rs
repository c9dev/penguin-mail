//! Where the reader goes when the row they are on leaves the list.

/// Only movement between single rows establishes a direction. Extending a
/// selection or refreshing the list must not reverse the person's last move.
#[derive(Default)]
pub struct Navigation {
    pub position: Option<usize>,
    pub backwards: bool,
}

impl Navigation {
    pub fn selected(&mut self, position: Option<usize>) {
        if let (Some(before), Some(after)) = (self.position, position)
            && before != after
        {
            self.backwards = after < before;
        }
        self.position = position;
    }
}

/// Chooses a row outside the removed range, preferring the navigation direction.
pub fn neighbour(len: usize, first: usize, last: usize, backwards: bool) -> Option<usize> {
    let before = first.checked_sub(1);
    let after = (last + 1 < len).then_some(last + 1);
    if backwards {
        before.or(after)
    } else {
        after.or(before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_row_opens_after_the_selection_or_else_the_one_before() {
        assert_eq!(neighbour(5, 1, 2, false), Some(3));
        assert_eq!(neighbour(5, 3, 4, false), Some(2));
        assert_eq!(neighbour(5, 0, 4, false), None);
        assert_eq!(neighbour(1, 0, 0, false), None);
    }

    #[test]
    fn moving_up_prefers_the_row_before_and_falls_back_at_the_top() {
        assert_eq!(neighbour(5, 2, 3, true), Some(1));
        assert_eq!(neighbour(5, 0, 1, true), Some(2));
        assert_eq!(neighbour(5, 0, 4, true), None);
        assert_eq!(neighbour(1, 0, 0, true), None);
    }

    #[test]
    fn navigation_tracks_moves_but_not_reselection_or_multiple_rows() {
        let mut navigation = Navigation::default();
        navigation.selected(Some(4));
        assert!(!navigation.backwards);
        navigation.selected(Some(3));
        assert!(navigation.backwards);
        navigation.selected(Some(3));
        assert!(navigation.backwards);
        navigation.selected(None);
        navigation.selected(Some(4));
        assert!(navigation.backwards);
        navigation.selected(Some(5));
        assert!(!navigation.backwards);
    }
}
