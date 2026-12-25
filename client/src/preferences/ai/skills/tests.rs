use std::path::Path;

use super::*;
use crate::assistant::sources::skills::Origin;

fn skill(id: &str, scripts: bool) -> Skill {
    Skill {
        id: id.into(),
        origin: Origin::PenguinMail,
        name: id.rsplit('/').next().unwrap().into(),
        description: "Does a thing".into(),
        folder: PathBuf::from("/skills").join(id),
        has_scripts: scripts,
    }
}

fn look(found: Vec<Skill>, blocked: Option<&str>) -> Look {
    Look {
        found,
        packaged_in: None,
        scripts_blocked: blocked.map(str::to_string),
    }
}

#[test]
fn a_skill_with_scripts_offers_allow_network_where_a_sandbox_exists() {
    let settings = Settings::default();
    let found = vec![
        skill("penguin-mail/plain", false),
        skill("penguin-mail/pdf", true),
    ];
    let group = skills_group(&settings, &look(found.clone(), None));
    assert!(
        group.rows[0].network.is_none(),
        "no scripts, nothing to allow"
    );
    let network = group.rows[1]
        .network
        .as_ref()
        .expect("a switch for scripts");
    assert_eq!(network.title, "Allow Network");
    assert!(!network.allowed);
    assert!(group.warning.is_none());
    // Without a sandbox the switch goes, and the group says why.
    let blocked = skills_group(&settings, &look(found, Some("No sandbox here.")));
    assert!(blocked.rows[1].network.is_none());
    assert_eq!(blocked.warning.unwrap().line, "No sandbox here.");
}

#[test]
fn a_saved_network_switch_shows_as_allowed() {
    let mut settings = Settings::default();
    network_change("penguin-mail/pdf", true).apply_to(&mut settings);
    let group = skills_group(
        &settings,
        &look(vec![skill("penguin-mail/pdf", true)], None),
    );
    assert!(group.rows[0].network.as_ref().unwrap().allowed);
}

#[test]
fn without_a_sandbox_the_group_says_why() {
    let settings = Settings::default();
    let packaged = Look {
        found: vec![skill("penguin-mail/pdf", true)],
        packaged_in: Some("Flatpak".into()),
        scripts_blocked: None,
    };
    let group = skills_group(&settings, &packaged);
    assert_eq!(group.count_line, "Not Available");
    let off = group.off.expect("skills are off");
    assert_eq!(off.title, "Skills Are Off in This Version");
    assert!(off.line.contains("Flatpak sandbox"), "{}", off.line);
    assert!(
        group.rows.is_empty(),
        "no skill is offered where none can run"
    );
    // A script with nothing to run it in says why on every platform.
    if cfg!(target_os = "macos") {
        assert!(scripts_blocked().unwrap().contains("on a Mac"));
    }
}

#[test]
fn a_skill_is_off_until_turned_on() {
    let mut settings = Settings::default();
    let found = vec![skill("claude-code/notes", false)];
    let group = skills_group(&settings, &look(found.clone(), None));
    assert!(!group.rows[0].enabled);
    assert_eq!(group.rows[0].use_name, "Use the skill notes");
    enable_change("claude-code/notes", true).apply_to(&mut settings);
    assert!(skills_group(&settings, &look(found.clone(), None)).rows[0].enabled);
    enable_change("claude-code/notes", false).apply_to(&mut settings);
    assert!(!skills_group(&settings, &look(found, None)).rows[0].enabled);
}

#[test]
fn the_group_counts_the_skills_and_names_the_folder_when_there_are_none() {
    let settings = Settings::default();
    let none = skills_group(&settings, &look(Vec::new(), None));
    assert_eq!(none.count_line, "0 skills");
    assert_eq!(none.empty.as_ref().unwrap().title, "No Skills Found");
    assert!(
        none.empty
            .unwrap()
            .line
            .contains(&skills::own_folder().to_string_lossy().to_string())
    );
    let one = skills_group(&settings, &look(vec![skill("penguin-mail/a", false)], None));
    assert_eq!(one.count_line, "1 skill");
    assert!(one.empty.is_none());
    assert_eq!(one.rows[0].line, "Penguin Mail: Does a thing");
}

#[test]
fn open_folder_makes_the_folder_and_names_it() {
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("penguin-mail").join("skills");
    assert!(!folder.exists());
    let made = make_folder(folder.clone()).unwrap();
    assert_eq!(made, folder);
    assert!(folder.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "readable by this user alone");
    }
    // Asking again is not an error.
    assert_eq!(make_folder(folder.clone()).unwrap(), folder);
    // A file in the way is said, not hidden.
    let blocker = parent.path().join("file");
    std::fs::write(&blocker, "x").unwrap();
    let why = make_folder(blocker.join("skills")).unwrap_err();
    assert!(
        why.starts_with("Could not make the skills folder:"),
        "{why}"
    );
}

#[cfg(unix)]
#[test]
fn a_linked_skill_folder_is_listed() {
    let elsewhere = tempfile::tempdir().unwrap();
    let source = elsewhere.path().join("pdf-tools");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(
        source.join("SKILL.md"),
        "---\nname: PDF Tools\ndescription: Reads PDFs\n---\nSteps.",
    )
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&source, root.path().join("pdf-tools")).unwrap();
    let found = skills::discover(&[(Origin::ClaudeCode, root.path().to_path_buf())]);
    let group = skills_group(&Settings::default(), &look(found, None));
    assert_eq!(group.rows.len(), 1);
    assert_eq!(group.rows[0].id, "claude-code/pdf-tools");
    assert_eq!(group.rows[0].name, "PDF Tools");
    assert_eq!(group.rows[0].line, "Claude Code: Reads PDFs");
    let _: &Path = root.path();
}
