//! An account's labels or folders as the sidebar lists them, and where
//! one lands when the person drags it or moves it from its menu. Free of
//! GTK, so plain tests check every rule; the sidebar and the window only
//! carry the answers out.

use std::collections::HashMap;

use mailrs_domain::{Label, LabelKind, Role};

/// One of an account's own labels or folders as the sidebar lists it.
#[derive(Debug, PartialEq, Eq)]
pub struct LabelRow<'a> {
    /// The standard mailbox above this subtree, when its parent has a role.
    pub under: Option<Role>,
    pub label: &'a Label,
    /// The part of the name after the last slash.
    pub leaf: &'a str,
    /// 1 at the top, one more for each slash in the name.
    pub depth: u32,
    /// False for a group, which holds only other folders.
    pub opens: bool,
}

/// The name a label nests under: "Work" for "Work/Clients", none at the top.
fn parent(name: &str) -> Option<&str> {
    name.rsplit_once('/').map(|(parent, _)| parent)
}

fn leaf(name: &str) -> &str {
    name.rsplit_once('/').map_or(name, |(_, leaf)| leaf)
}

fn parent_key(name: &str) -> (&str, &str) {
    // Only the first Inbox component is case insensitive, even in a nested path.
    let (root, rest) = name.split_at(name.find('/').unwrap_or(name.len()));
    (
        if root.eq_ignore_ascii_case("INBOX") {
            "INBOX"
        } else {
            root
        },
        rest,
    )
}

/// An account's labels and folders with the groups that hold folders, each
/// under its parent, so "Work/Clients" sits under "Work" even where the
/// server keeps no mail in "Work". Siblings go in the order the person
/// gave them, from `positions` by id, and the ones never moved follow by
/// name, ignoring case.
pub fn label_rows<'a>(labels: &'a [Label], positions: &HashMap<String, i64>) -> Vec<LabelRow<'a>> {
    let parents: HashMap<_, Role> = labels
        .iter()
        .filter_map(|label| {
            label
                .role
                .filter(|role| *role != Role::Important)
                .map(|role| (parent_key(&label.name), role))
        })
        .collect();
    let mut rows: Vec<LabelRow<'a>> = labels
        .iter()
        .filter(|l| matches!(l.kind, LabelKind::User | LabelKind::Group))
        .map(|label| {
            let ancestor = label.name.match_indices('/').rev().find_map(|(at, _)| {
                parents
                    .get(&parent_key(&label.name[..at]))
                    .map(|role| (at, *role))
            });
            LabelRow {
                under: ancestor.map(|(_, role)| role),
                label,
                leaf: leaf(&label.name),
                depth: 1 + label.name[ancestor.map_or(0, |(at, _)| at)..]
                    .matches('/')
                    .count() as u32,
                opens: label.kind == LabelKind::User,
            }
        })
        .collect();
    let by_name: HashMap<_, &str> = rows
        .iter()
        .map(|row| (parent_key(&row.label.name), row.label.id.as_str()))
        .collect();
    // Each row sorts by the place of every label on its path, so a child
    // follows its parent and siblings keep the person's order among them.
    let place = |name: &str| -> Vec<(bool, i64, String, String)> {
        let ends = name
            .match_indices('/')
            .map(|(at, _)| at)
            .chain([name.len()]);
        ends.map(|end| {
            let path = parent_key(&name[..end]);
            let position = by_name
                .get(&path)
                .and_then(|id| positions.get(*id))
                .copied();
            let segment = if path.1.is_empty() {
                path.0
            } else {
                leaf(path.1)
            };
            (
                position.is_none(),
                position.unwrap_or(0),
                segment.to_lowercase(),
                segment.to_string(),
            )
        })
        .collect()
    };
    rows.sort_by_cached_key(|row| place(&row.label.name));
    rows
}

/// What folding says of one row of an account's list.
#[derive(Debug, PartialEq, Eq)]
pub struct Fold {
    /// The row has subfolders under it, so it gets a disclosure control.
    pub parent: bool,
    /// An ancestor is folded, so the row is out of sight.
    pub hidden: bool,
}

/// Works out each row's fold from the rows in list order as (depth, key).
/// A keyed row owns the deeper rows that follow it. `collapsed` holds the keys
/// folded shut.
///
/// shortcut: a folder row the person hid hands its subfolders to the row
/// before it, so folding that row folds them too; fix it by carrying the
/// parent's key on each row.
pub fn fold(rows: &[(u32, Option<&str>)], collapsed: &[String]) -> Vec<Fold> {
    let mut shut: Option<u32> = None;
    rows.iter()
        .enumerate()
        .map(|(at, (depth, key))| {
            if shut.is_some_and(|top| *depth <= top) {
                shut = None;
            }
            let hidden = shut.is_some();
            let parent = key.is_some() && rows.get(at + 1).is_some_and(|next| next.0 > *depth);
            if parent && !hidden && key.is_some_and(|key| collapsed.iter().any(|c| c == key)) {
                shut = Some(*depth);
            }
            Fold { parent, hidden }
        })
        .collect()
}

/// An account's tags in the order the sidebar lists them, after its
/// labels and folders. Tags are flat: Outlook's master categories do not
/// nest, so a slash in a name is part of the name, and they stay out of
/// [`label_rows`], whose moves and drops all assume a tree.
pub fn tag_rows(labels: &[Label]) -> Vec<&Label> {
    let mut tags: Vec<&Label> = labels.iter().filter(|l| l.kind == LabelKind::Tag).collect();
    tags.sort_by_cached_key(|l| l.name.to_lowercase());
    tags
}

/// Which part of a row a dragged label is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// The upper third: before the row, beside it.
    Before,
    /// The middle third: inside the row's label.
    Inside,
    /// The lower third: after the row, beside it.
    After,
}

/// The zone at `y` down a row `height` tall.
pub fn zone(y: f64, height: f64) -> Zone {
    if y < height / 3.0 {
        Zone::Before
    } else if y > height * 2.0 / 3.0 {
        Zone::After
    } else {
        Zone::Inside
    }
}

/// Where a label goes: its whole new name, and its new siblings' ids in
/// order, itself among them under its present id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub name: String,
    pub order: Vec<String>,
}

/// Why a drop is turned down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The target is the label itself or nested under it.
    OwnSubtree,
    /// Another label already has this name at the target depth.
    Taken(String),
}

/// Where label `dragged` lands when dropped on `zone` of the row for
/// `target`. `rows` are the account's rows in sidebar order. `Ok(None)`
/// when the drop changes nothing.
pub fn place(
    rows: &[LabelRow<'_>],
    dragged: &str,
    target: &str,
    zone: Zone,
) -> Result<Option<Placement>, Refusal> {
    let find = |id: &str| rows.iter().find(|row| row.label.id == id);
    let (Some(moving), Some(onto)) = (find(dragged), find(target)) else {
        return Ok(None);
    };
    if dragged == target {
        return Ok(None);
    }
    let old = moving.label.name.as_str();
    if onto
        .label
        .name
        .match_indices('/')
        .any(|(at, _)| parent_key(&onto.label.name[..at]) == parent_key(old))
    {
        return Err(Refusal::OwnSubtree);
    }
    let under = match zone {
        Zone::Inside => Some(onto.label.name.as_str()),
        Zone::Before | Zone::After => parent(&onto.label.name),
    };
    let name = if parent(old).map(parent_key) == under.map(parent_key) {
        old.to_string()
    } else {
        match under {
            Some(under) => format!("{under}/{}", leaf(old)),
            None => leaf(old).to_string(),
        }
    };
    // Gmail compares label names ignoring case, so two that differ only
    // in case would clash there.
    if name != old
        && rows
            .iter()
            .any(|row| row.label.id != dragged && row.label.name.eq_ignore_ascii_case(&name))
    {
        return Err(Refusal::Taken(name));
    }
    let now = siblings(rows, under);
    let mut order: Vec<String> = now.iter().filter(|id| *id != dragged).cloned().collect();
    let at = match zone {
        Zone::Inside => order.len(),
        Zone::Before | Zone::After => {
            let at = order
                .iter()
                .position(|id| id == target)
                .unwrap_or(order.len());
            if zone == Zone::After { at + 1 } else { at }
        }
    };
    order.insert(at.min(order.len()), dragged.to_string());
    if name == old && order == now {
        return Ok(None);
    }
    Ok(Some(Placement { name, order }))
}

/// The ids of the rows directly under `under`, or at the top for none, in
/// sidebar order.
fn siblings(rows: &[LabelRow<'_>], under: Option<&str>) -> Vec<String> {
    let under = under.map(parent_key);
    rows.iter()
        .filter(|row| parent(&row.label.name).map(parent_key) == under)
        .map(|row| row.label.id.clone())
        .collect()
}

/// Moves label `id` one place up (`-1`) or down (`1`) among its
/// siblings, keeping its name. None at either end.
pub fn step(rows: &[LabelRow<'_>], id: &str, by: i32) -> Option<Placement> {
    let label = rows.iter().find(|row| row.label.id == id)?.label;
    let mut order = siblings(rows, parent(&label.name));
    let at = order.iter().position(|sibling| sibling == id)?;
    let to = at
        .checked_add_signed(by as isize)
        .filter(|to| *to < order.len())?;
    order.swap(at, to);
    Some(Placement {
        name: label.name.clone(),
        order,
    })
}

/// Which of Move Up and Move Down a label's menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moves {
    pub up: bool,
    pub down: bool,
}

/// The moves [`step`] can make for label `id`: none up for the first of
/// its siblings, none down for the last, and neither for an only child.
pub fn moves(rows: &[LabelRow<'_>], id: &str) -> Moves {
    Moves {
        up: step(rows, id, -1).is_some(),
        down: step(rows, id, 1).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mailrs_domain::{Label, LabelKind, Role};

    use super::{Placement, Refusal, Zone, label_rows, moves, place, step, zone};

    fn label(name: &str, kind: LabelKind) -> Label {
        Label {
            role: None,
            account_id: 1,
            id: format!("id:{name}"),
            name: name.to_string(),
            kind,
            color: None,
        }
    }

    /// Personal holds bills and Important, Work holds bugs, as the owner's
    /// Gmail shows them.
    fn owner_labels() -> Vec<Label> {
        [
            "Personal",
            "Personal/bills",
            "Personal/Important",
            "Work",
            "Work/bugs",
        ]
        .into_iter()
        .map(|name| label(name, LabelKind::User))
        .collect()
    }

    fn names(labels: &[Label], positions: &HashMap<String, i64>) -> Vec<String> {
        label_rows(labels, positions)
            .iter()
            .map(|row| row.label.name.clone())
            .collect()
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| format!("id:{name}")).collect()
    }

    fn placed(name: &str, order: &[&str]) -> Result<Option<Placement>, Refusal> {
        Ok(Some(Placement {
            name: name.to_string(),
            order: ids(order),
        }))
    }

    #[test]
    fn a_folded_folder_hides_every_row_below_it_and_nothing_else() {
        let rows = [
            (1, Some("inbox")),
            (1, Some("work")),
            (2, Some("work/a")),
            (3, Some("work/a/b")),
            (2, Some("work/c")),
            (1, Some("home")),
        ];
        let state = |collapsed: &[&str]| -> Vec<(bool, bool)> {
            let collapsed: Vec<String> = collapsed.iter().map(|c| c.to_string()).collect();
            super::fold(&rows, &collapsed)
                .into_iter()
                .map(|f| (f.parent, f.hidden))
                .collect()
        };
        let open = [
            (false, false),
            (true, false),
            (true, false),
            (false, false),
            (false, false),
            (false, false),
        ];
        assert_eq!(state(&[]), open);
        let work = state(&["work"]);
        assert_eq!(
            work.iter().map(|f| f.1).collect::<Vec<_>>(),
            [false, false, true, true, true, false]
        );
        // A leaf, and a folder inside a folded one, change nothing more.
        assert_eq!(state(&["home", "inbox"]), open);
        assert_eq!(state(&["work", "work/a"]), work);
        let inner = state(&["work/a"]);
        assert_eq!(
            inner.iter().map(|f| f.1).collect::<Vec<_>>(),
            [false, false, false, true, false, false]
        );
    }

    #[test]
    fn tags_list_flat_by_name_and_never_join_the_tree_of_labels() {
        let labels = vec![
            label("Work", LabelKind::User),
            label("zebra/crossing", LabelKind::Tag),
            label("Blue", LabelKind::Tag),
        ];
        let names: Vec<&str> = super::tag_rows(&labels)
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(names, ["Blue", "zebra/crossing"]);
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn inbox_children_follow_the_role_not_the_previous_alphabetical_folder() {
        let mut inbox = label("INBOX", LabelKind::System);
        inbox.role = Some(mailrs_domain::Role::Inbox);
        let mut sent = label("INBOX/Sent Items", LabelKind::System);
        sent.role = Some(mailrs_domain::Role::Sent);
        let labels = [
            inbox,
            sent,
            label("Google", LabelKind::User),
            label("INBOX/Aliexpress", LabelKind::User),
            label("INBOX/Lists", LabelKind::User),
            label("INBOX/Lists/Rust", LabelKind::User),
            label("INBOX/Sent Items/Receipts", LabelKind::User),
            label("Postmaster", LabelKind::User),
            label("Postmaster/dmarc", LabelKind::User),
        ];
        let rows = label_rows(&labels, &HashMap::new());
        let under = |role| {
            rows.iter()
                .filter(|row| row.under == role)
                .map(|row| (row.leaf, row.depth))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            under(Some(mailrs_domain::Role::Inbox)),
            [("Aliexpress", 2), ("Lists", 2), ("Rust", 3)]
        );
        assert_eq!(under(Some(mailrs_domain::Role::Sent)), [("Receipts", 2)]);
        assert_eq!(
            under(None),
            [("Google", 1), ("Postmaster", 1), ("dmarc", 2)]
        );
    }

    #[test]
    fn inbox_children_accept_the_servers_mixed_case_prefix() {
        for name in ["INBOX", "Inbox", "inbox"] {
            let mut inbox = label(name, LabelKind::System);
            inbox.role = Some(Role::Inbox);
            let mut archive = label("Archive", LabelKind::System);
            archive.role = Some(Role::Archive);
            let labels = [
                inbox,
                archive,
                label("Google", LabelKind::User),
                label("Inbox/Aliexpress", LabelKind::User),
                label("Inbox/Allegro", LabelKind::User),
                label("Inbox/Lists", LabelKind::User),
                label("Inbox/Lists/Rust", LabelKind::User),
                label("archive/Separate", LabelKind::User),
            ];
            let rows = label_rows(&labels, &HashMap::new());
            let children: Vec<_> = rows
                .iter()
                .filter(|row| row.under == Some(Role::Inbox))
                .map(|row| (row.leaf, row.depth))
                .collect();
            assert_eq!(
                children,
                [("Aliexpress", 2), ("Allegro", 2), ("Lists", 2), ("Rust", 3)]
            );
            assert!(
                rows.iter()
                    .find(|row| row.leaf == "Separate")
                    .unwrap()
                    .under
                    .is_none()
            );
        }
    }

    #[test]
    fn nested_system_parents_accept_only_the_inbox_prefix_in_mixed_case() {
        for prefix in ["INBOX", "Inbox", "inbox"] {
            for child_prefix in ["INBOX", "Inbox", "inbox"] {
                let mut inbox = label("INBOX", LabelKind::System);
                inbox.role = Some(Role::Inbox);
                let mut sent = label(&format!("{prefix}/Sent Items"), LabelKind::System);
                sent.role = Some(Role::Sent);
                let labels = [
                    inbox,
                    sent,
                    label(
                        &format!("{child_prefix}/Sent Items/Receipts"),
                        LabelKind::User,
                    ),
                    label(
                        &format!("{child_prefix}/Sent Items/Receipts/2026"),
                        LabelKind::User,
                    ),
                    label(
                        &format!("{child_prefix}/sent items/Separate"),
                        LabelKind::User,
                    ),
                    label("InboxOther/Sent Items/Unrelated", LabelKind::User),
                ];
                let rows = label_rows(&labels, &HashMap::new());
                for (leaf, under, depth) in [
                    ("Receipts", Some(Role::Sent), 2),
                    ("2026", Some(Role::Sent), 3),
                    ("Separate", Some(Role::Inbox), 3),
                    ("Unrelated", None, 3),
                ] {
                    let row = rows.iter().find(|row| row.leaf == leaf).unwrap();
                    assert_eq!((row.under, row.depth), (under, depth), "{}", row.label.name);
                }
            }
        }
    }

    #[test]
    fn mixed_case_inbox_children_sort_with_their_parent_and_its_position() {
        for prefix in ["INBOX", "Inbox", "inbox"] {
            for child_prefix in ["INBOX", "Inbox", "inbox"] {
                let mut inbox = label("INBOX", LabelKind::System);
                inbox.role = Some(Role::Inbox);
                let lists = label(&format!("{prefix}/Lists"), LabelKind::User);
                let zebra = label(&format!("{prefix}/Zebra"), LabelKind::User);
                let ordered = HashMap::from([(lists.id.clone(), 0), (zebra.id.clone(), 1)]);
                let reversed = HashMap::from([(lists.id.clone(), 1), (zebra.id.clone(), 0)]);
                let labels = [
                    inbox,
                    lists,
                    zebra,
                    label(&format!("{child_prefix}/Lists/Rust"), LabelKind::User),
                ];
                for (positions, expected) in [
                    (HashMap::new(), ["Lists", "Rust", "Zebra"]),
                    (ordered, ["Lists", "Rust", "Zebra"]),
                    (reversed, ["Zebra", "Lists", "Rust"]),
                ] {
                    let rows = label_rows(&labels, &positions);
                    let leaves: Vec<_> = rows.iter().map(|row| row.leaf).collect();
                    assert_eq!(leaves, expected, "{prefix}, {child_prefix}, {positions:?}");
                }
            }
        }
    }

    #[test]
    fn a_group_nests_its_folders_but_opens_nothing() {
        let labels = [
            label("Work/Clients", LabelKind::User),
            label("INBOX", LabelKind::System),
            label("Work", LabelKind::Group),
            label("receipts", LabelKind::User),
        ];
        let rows: Vec<(&str, u32, bool)> = label_rows(&labels, &HashMap::new())
            .iter()
            .map(|row| (row.leaf, row.depth, row.opens))
            .collect();
        assert_eq!(
            rows,
            [
                ("receipts", 1, true),
                ("Work", 1, false),
                ("Clients", 2, true)
            ]
        );
    }

    #[test]
    fn siblings_go_in_the_stored_order_and_the_rest_follow_by_name() {
        let labels = owner_labels();
        let positions = HashMap::from([
            ("id:Work".to_string(), 0),
            ("id:Personal/Important".to_string(), 0),
        ]);
        assert_eq!(
            names(&labels, &positions),
            [
                "Work",
                "Work/bugs",
                "Personal",
                "Personal/Important",
                "Personal/bills"
            ]
        );
    }

    #[test]
    fn the_top_third_is_before_the_middle_inside_and_the_bottom_after() {
        assert_eq!(zone(2.0, 30.0), Zone::Before);
        assert_eq!(zone(15.0, 30.0), Zone::Inside);
        assert_eq!(zone(28.0, 30.0), Zone::After);
    }

    #[test]
    fn a_nested_label_dropped_beside_a_top_one_leaves_its_parent() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(
            place(&rows, "id:Work/bugs", "id:Personal", Zone::Before),
            placed("bugs", &["Work/bugs", "Personal", "Work"])
        );
    }

    #[test]
    fn a_label_dropped_after_a_nested_one_joins_that_parent_beside_it() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(
            place(&rows, "id:Work/bugs", "id:Personal/bills", Zone::After),
            placed(
                "Personal/bugs",
                &["Personal/bills", "Work/bugs", "Personal/Important"]
            )
        );
    }

    #[test]
    fn a_label_dropped_inside_another_nests_under_it_last() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(
            place(&rows, "id:Work/bugs", "id:Personal", Zone::Inside),
            placed(
                "Personal/bugs",
                &["Personal/bills", "Personal/Important", "Work/bugs"]
            )
        );
    }

    #[test]
    fn a_top_label_moved_among_its_siblings_keeps_its_name() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(
            place(&rows, "id:Work", "id:Personal", Zone::Before),
            placed("Work", &["Work", "Personal"])
        );
    }

    #[test]
    fn a_drop_where_the_label_already_is_changes_nothing() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(place(&rows, "id:Work", "id:Work", Zone::Inside), Ok(None));
        assert_eq!(
            place(&rows, "id:Work", "id:Personal", Zone::After),
            Ok(None)
        );
        assert_eq!(
            place(&rows, "id:Work/bugs", "id:Work", Zone::Inside),
            Ok(None)
        );
    }

    #[test]
    fn a_label_cannot_go_inside_its_own_subtree() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(
            place(&rows, "id:Personal", "id:Personal/bills", Zone::Inside),
            Err(Refusal::OwnSubtree)
        );
        assert_eq!(
            place(&rows, "id:Personal", "id:Personal/bills", Zone::Before),
            Err(Refusal::OwnSubtree)
        );
    }

    #[test]
    fn mixed_case_inbox_siblings_move_without_renaming() {
        for prefix in ["INBOX", "Inbox", "inbox"] {
            for other_prefix in ["INBOX", "Inbox", "inbox"] {
                let python = format!("{prefix}/Lists/Python");
                let rust = format!("{other_prefix}/Lists/Rust");
                let labels = [
                    label(&python, LabelKind::User),
                    label(&rust, LabelKind::User),
                    label("Inbox/lists/Separate", LabelKind::User),
                ];
                let rows = label_rows(&labels, &HashMap::new());
                let (python_id, rust_id) = (&labels[0].id, &labels[1].id);
                let offered = |id| {
                    let m = moves(&rows, id);
                    (m.up, m.down)
                };
                assert_eq!(offered(python_id), (false, true));
                assert_eq!(offered(rust_id), (true, false));
                assert_eq!(offered(&labels[2].id), (false, false));
                let python_down = Placement {
                    name: python.clone(),
                    order: vec![rust_id.clone(), python_id.clone()],
                };
                let rust_up = Placement {
                    name: rust.clone(),
                    order: python_down.order.clone(),
                };
                assert_eq!(step(&rows, python_id, 1), Some(python_down.clone()));
                assert_eq!(step(&rows, rust_id, -1), Some(rust_up.clone()));
                assert_eq!(
                    place(&rows, python_id, rust_id, Zone::After),
                    Ok(Some(python_down))
                );
                assert_eq!(
                    place(&rows, rust_id, python_id, Zone::Before),
                    Ok(Some(rust_up))
                );
                assert_eq!(place(&rows, python_id, rust_id, Zone::Before), Ok(None));
                assert_eq!(place(&rows, rust_id, python_id, Zone::After), Ok(None));
            }
        }
    }

    #[test]
    fn mixed_case_inbox_subtrees_refuse_drops_but_distinct_paths_do_not() {
        for prefix in ["INBOX", "Inbox", "inbox"] {
            for child_prefix in ["INBOX", "Inbox", "inbox"] {
                let labels = [
                    label(&format!("{prefix}/Lists"), LabelKind::User),
                    label(&format!("{child_prefix}/Lists/Rust"), LabelKind::User),
                    label(&format!("{child_prefix}/Lists/Rust/Tools"), LabelKind::User),
                    label(&format!("{child_prefix}/lists/Rust"), LabelKind::User),
                    label(&format!("{child_prefix}/ListsMore/Rust"), LabelKind::User),
                    label("InboxOther/Lists/Rust", LabelKind::User),
                ];
                let rows = label_rows(&labels, &HashMap::new());
                for child in &labels[1..3] {
                    for zone in [Zone::Inside, Zone::Before, Zone::After] {
                        assert_eq!(
                            place(&rows, &labels[0].id, &child.id, zone),
                            Err(Refusal::OwnSubtree)
                        );
                    }
                }
                for unrelated in &labels[3..] {
                    assert!(matches!(
                        place(&rows, &labels[0].id, &unrelated.id, Zone::Inside),
                        Ok(Some(_))
                    ));
                }
            }
        }
    }

    #[test]
    fn a_label_cannot_take_a_name_that_exists_at_the_target_depth() {
        let mut labels = owner_labels();
        labels.push(label("personal/BUGS", LabelKind::User));
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(
            place(&rows, "id:Work/bugs", "id:Personal", Zone::Inside),
            Err(Refusal::Taken("Personal/bugs".into()))
        );
    }

    #[test]
    fn move_up_and_down_swap_a_label_with_its_neighbour_and_stop_at_the_ends() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        assert_eq!(
            step(&rows, "id:Personal/Important", -1),
            Some(Placement {
                name: "Personal/Important".into(),
                order: ids(&["Personal/Important", "Personal/bills"]),
            })
        );
        assert_eq!(step(&rows, "id:Personal/bills", -1), None);
        assert_eq!(step(&rows, "id:Work", 1), None);
    }

    #[test]
    fn a_label_offers_only_the_moves_that_have_somewhere_to_go() {
        let labels = owner_labels();
        let rows = label_rows(&labels, &HashMap::new());
        let offered = |id: &str| {
            let moves = moves(&rows, id);
            (moves.up, moves.down)
        };
        assert_eq!(offered("id:Personal"), (false, true));
        assert_eq!(offered("id:Work"), (true, false));
        assert_eq!(offered("id:Personal/Important"), (true, false));
        // The only label inside Work has nowhere to move.
        assert_eq!(offered("id:Work/bugs"), (false, false));
    }
}
