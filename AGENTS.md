# Penguin Mail

Mail and calendar for Linux, in Rust: GTK4, libadwaita, WebKitGTK 6, a tray
icon, several accounts synced into SQLite. Targets Ubuntu 26.04 and Rust
1.98. The crate map is in `CONTRIBUTING.md` under "How it is built"; the words
the code uses are in `CONTEXT.md`. Read both before changing behaviour.

## Where to look

- GitHub Issues: the public backlog. Start here when asked what is left
  or what to do next.
- `CONTEXT.md`: the glossary. A new domain term goes in here in the same
  change that introduces it.
- `docs/accessibility.md`, `docs/assistant.md`, `docs/setup.md`,
  `po/README.md`: read the one matching the area you touch.

## The gate

A change is done when all four pass on the tree you are about to commit,
run after your last edit:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
scripts/update-po.sh --check      # stale? run scripts/update-po.sh, commit the result
scripts/a11y-names.sh             # only when you touched the UI; exits 1 on an unnamed control
```

Any edit to a file holding translatable strings moves line numbers in
`po/penguin-mail.pot`, so `--check` goes stale from edits that change no
words. Run it last.

Read exit statuses from the command itself. `cargo test | tail` reports
`tail`'s status; use `${pipestatus[1]}` in zsh, or send the output to a
file and check `$?`. Never pipe `scripts/a11y-names.sh`: its Xvfb child
holds the pipe open and the command hangs.

On macOS, `scripts/install-macos.sh` builds `/Applications/Penguin Mail.app` against
Homebrew's GTK; `scripts/drive-macos.sh` drives the demo there without
touching the person's mouse or keyboard, and `scripts/clippy-linux.sh`
lints the Linux build from macOS. Neither runs Linux's tests.
Debug builds on macOS leave every earlier compile's object files in
`target/`: run `scripts/prune-target.sh --objects` at the end of a task,
and the script without `--objects` after changing a Cargo.toml or
Cargo.lock (`CONTRIBUTING.md`, "Keeping target/ in bounds").

## Testing traps

- **One GTK test per test binary.** GTK belongs to the thread that
  starts it and the harness gives each test its own thread, so a second
  test calling `gtk::init()` crashes the binary with SIGSEGV. The one
  that exists is in `app/src/ui/composer/richbuffer.rs`; fold new GTK
  checks into it, or test the logic without widgets. Its checks run on
  a thread that never ends: WebKit takes that thread as its main thread,
  and when it ended WebKit sometimes deadlocked tearing down its run
  loop, which hung the whole suite.
- **New test files go into the crate's one binary.** Each file directly
  in `tests/` is a binary of its own that links the whole dependency
  tree again, up to 200 MB in a debug build, and cargo keeps a copy of
  each after every manifest change. ffi, store, jmap, gmail, dav, graph
  and mime gather theirs under `tests/<name>/main.rs`: put a new file
  there and add its `mod` line. A file gets a binary of its own only
  when it needs a process of its own: it starts Docker, or it changes
  something the whole process shares without a lock every other test
  takes, as `ffi/tests/words.rs` binds a language.
- **Picture decoding.** GDK decodes PNG, JPEG and TIFF in this process;
  every other format, and every gdk-pixbuf load or save, goes to
  glycin's sandboxed loader. Go through `app/src/ui/texture.rs` rather
  than calling `gdk::Texture::from_bytes` or gdk-pixbuf on the GTK
  thread, and build test pictures from `gdk::MemoryTexture`.
- **GnuPG tests** build a throwaway keyring and skip when `gpg` or
  `gpgsm` is missing. `PENGUIN_MAIL_REQUIRE_CRYPTO=1` turns the skip into
  a failure. Fixtures write `pinentry-program /bin/false` into
  `gpg-agent.conf`; keep that in any new fixture, or each run puts a
  trust dialog on the screen of whoever runs them. In product code, every `gpg` and
  `gpgsm` run goes through `mailrs_pgp::gnupg::Program::run`, which takes
  `Pinentry::Never` (`--pinentry-mode error`) or `Pinentry::MayAsk`; only
  decrypting, signing and importing a file the person picked may ask for
  a passphrase. A test that imports a passphrase-protected PKCS#12 file
  names a pinentry script that answers from the fixture
  (`smime/tests/import.rs`), so nobody is asked.
- **Sandbox tests** for skill scripts run real `bwrap` and skip when it
  is missing or cannot start, as in an unprivileged container.
  `PENGUIN_MAIL_REQUIRE_SANDBOX=1` turns the skip into a failure.
- **Docker tests** (`testmail/`, `imap/tests/dovecot*.rs`,
  `sync/tests/dovecot.rs`) start Dovecot and Mailpit and skip when Docker
  is missing or cannot start. `PENGUIN_MAIL_REQUIRE_IMAP=1` turns the skip
  into a failure; CI's `imap` job sets it and the gate does not. The tests
  never pull an image (`docker create --pull never`); run
  `scripts/test-images.sh` once on a new computer. Radicale serves the
  CalDAV and CardDAV tests, and `Profile::Sieve` Dovecot's ManageSieve. The
  files under `imap/tests/` and `sync/tests/` hold one test each, because
  that test points `SSL_CERT_FILE` at a root made for the run: add a step
  to it rather than a second test. The sync suite spawns its body on a
  runtime built with `mailrs_sync::WORKER_STACK`, as the app does, so a
  stack too small for a debug build fails there. Containers
  go by id when a test ends; one left by a killed run carries the label
  `io.github.c9dev.penguin-mail.test`. Remove it by its id.
- **Migrations** live in one ordered array in `store/src/schema.rs`,
  numbered by position and tracked with `PRAGMA user_version`. Append
  only. Two branches that each add one collide on the number: renumber
  the later one on merge. Tests that hand-build an old schema must
  contain every table a later migration touches.

## Seeing the UI

`cargo run -p mailrs -- --demo` opens three sample accounts in a
throwaway store; nothing talks to Google. With no display, run it under
`Xvfb` and `dbus-run-session`; `scripts/a11y-names.sh` shows the full
recipe, including waiting for the window to reach the accessibility bus.
Take screenshots of the hidden display with `scripts/demo-shot.sh out.png`
(`--run drive.py` clicks or types first). It takes down the accessibility
registry it starts; a hand-made recipe leaves one running for every shot.
The scripts also set `GNUPGHOME` to a folder in their sandbox. A recipe
that only moves `HOME` still reaches your own gpg-agent, and a secret
key it imports lands in your keyring.
Render SVGs with `rsvg-convert`: ImageMagick mangles gradients and makes
a good icon look broken.

## Two front ends

Penguin Mail has two front ends over the same Rust: the GTK app in `app/`
(Linux, Windows and macOS) and the SwiftUI app in `macos/` (macOS 26 and
later), which reaches Rust through `ffi/`. A change to the GTK app never has
to touch the Mac side: the Mac app has a maintainer who brings GTK features
over.

- **Build it once.** What a window decides goes into `client` or `sync`,
  and both front ends call it; only the drawing is per front end. When
  the Mac app needs logic that still sits in `app/`, moving it out is part
  of that port, not a refactor for later. `docs/macos-native.md` has the
  Mac app's rules.
- **The Mac app follows on its own.** A pull request for the GTK app needs
  no ffi call, no Swift view and no line in `macos/parity.toml`.
  `scripts/mac-parity.py` lists every string only the GTK app shows that
  `macos/parity.toml` does not cover, and every entry that no longer
  applies. It only reports and always exits 0. The Mac app's maintainer
  works through the list: port the feature, or record it as `missing`
  (with a follow-up in `docs/macos-native.md`), `linux_only`, or `mac_has`
  when the Mac does it its own way.
- **Bringing `main` into a Mac branch.** After a rebase or a merge, run
  `scripts/update-po.sh` and `scripts/mac-parity.py`. A new line is a GTK
  feature `main` added: port it, or list it as `missing`. Where both sides
  changed the same GTK code, keep `main`'s behavior and move it into the
  shared code the branch made, so the Mac gets it too.
- **The Mac app's name** comes from `macos/App/edition`, which makes it the
  preview or the main app. Ask for it rather than spelling it out: scripts
  and workflows through `scripts/mac-edition.sh`, Rust through
  `client/src/update/edition.rs`.

## How the code is shaped

- **Mail actions live in `sync`**, not in windows. Archive, flag,
  label, list a mailbox, change an automatic reply: one module each in
  `sync`, called by both the window and the assistant. A window that
  starts doing its own Gmail work is drifting.
- **Late answers.** Any `await` in the UI can finish after the reader
  has moved to another conversation. A run that talks to the window
  holds a `Wanted` (`client/src/wanted.rs`) for the `Target` it started on
  and reaches its effect port only through it: `wait` and `ask` drop an
  answer once that target has left the screen, and `on_screen` makes a
  change only while it is there. The thread run
  (`client/src/open_thread/run.rs`) and the engine run
  (`client/src/protection/run.rs`) work this way, each with a fake window
  and tests. New work on the open thread belongs in the thread run as a
  step; decide what it leaves stale in `Stale::after`. Window code that
  awaits outside a run, such as a dialog, keeps the target it started
  from and checks `ConversationView::is_showing(&target)` before
  touching the view. The same goes for a window or an account resolved
  before an `await`: resolve it again after, or move the `await` ahead
  of it. A main window held across a wait can close in the meantime,
  and a held `Rc` keeps the struct, not the window's place in the app
  (`App::open_mail_file` shows the pattern).
- **The open thread changes through named methods** on
  `ConversationView` (`bodies_arrived`, `translated`, `engine_answered`,
  and so on), and is read through `read` and `find`. Add a named change
  rather than reaching into `OpenThread`, and put its data half on
  `OpenThread` (`take_bodies`, `take_engine_answer`), so the thread
  run's fake changes the thread the way the view does. Inline picture
  types and their address codec live in `client/src/inline.rs`; the
  thread's picture methods are in `client/src/open_thread/inline.rs`.
- **Architecture vocabulary** is the `codebase-design` skill's: module,
  interface, depth, seam, adapter, leverage, locality. A seam gets
  introduced when a second adapter exists, not before.

## Words a person reads

- Every user-facing string goes through `mailrs_domain::translate`
  (`gettext`, `ngettext`, `fill`, `fill_plural`), placeholders named
  like `{reason}`. A new file with such strings goes into
  `po/POTFILES.in`; `update-po.sh` warns when the list drifts.
- `po/pt_PT.po` is kept complete: translate new strings into European
  Portuguese in the same change.
- Write source strings in American English (color, organize, canceled).
  British English is `po/en_GB.po`, generated by `scripts/en-gb.py` when
  `scripts/update-po.sh` runs; never edit it by hand, change the rules.
- Prose in the UI, comments, docs, and commit messages follows the
  stop-slop and unslop rules: plain statements, no em dashes, no
  adverbs propping up verbs. Comments explain why, in full sentences,
  matching the density of the code around them.

## The changelog

A change someone using the app would notice gets a line under
`## Unreleased` in `CHANGELOG.md`, in the same commit, under `### New`,
`### Improved` or `### Fixed`. Write it for that person: what they can now
do or what stopped going wrong, in plain words, one line. "Search finds
mail in every account again", not "Pass the account filter through to the
listing". Refactors, tests, CI and docs get no line. `scripts/release.sh`
turns the section into the release notes.

## Commits

Subject: one plain sentence saying what changed for a person or for the
code, capitalised, no prefix, no full stop ("Let a recipient field take
the cursor back", "Put the engine run behind a desk and an effect
port"). Body: why, and anything a reviewer would otherwise have to
rediscover. Commit on `main` in small steps; push when asked.

Parallel agents work in worktrees under `.claude/worktrees/`
(gitignored). After merging one, remove its worktree and delete both
its branches; `git log main..<branch>` must be empty before a delete.

## The app icon

The app icon is an envelope that is also a penguin, drawn in GNOME's
style: front view, a darker bottom edge for thickness, no drop shadow.
The ink frame (`#2a2623`) is the hood, the flap's V is the widow's peak,
the paper (`#fbf7f0`) is the face, and an orange beak (`#e8660c`) sits
where a seal would. A 16 px copy is drawn on whole pixels, and the
symbolic icon is the same shape in one colour. New icons follow this
idiom.

## Agent skills

### Issue tracker

Issues live in GitHub Issues for c9dev/penguin-mail, through the `gh` CLI. Anyone can open one, through the forms in `.github/ISSUE_TEMPLATE/`.

### Triage labels

The five triage labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. The issue forms add `needs-triage`.

### Domain docs

Single-context: one `CONTEXT.md` at the repo root.
