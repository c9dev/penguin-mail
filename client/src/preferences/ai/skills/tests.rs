use super::*;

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
