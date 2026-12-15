//! Penguin Mail: mail and calendar for Linux.

// A release build owns no console: without this the Start Menu and
// Explorer open one behind the window. Debug builds keep theirs for
// the logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(test)]
mod accent_contrast;
mod app;
mod autostart;
#[cfg(target_os = "macos")]
mod bundle;
mod clock_format;
#[cfg(all(target_os = "macos", debug_assertions))]
mod drive;
mod goa;
mod icon_theme;
mod key_file;
mod keyring_plug;
mod logging;
mod logos;
// The tests check its spawner on Linux too, where GTK's tests run.
#[cfg(any(test, all(target_os = "macos", feature = "native-mac")))]
mod native;
mod old_id;
mod photos;
#[cfg(test)]
mod text_contrast;
mod theme;
mod tray;
mod ui;
mod unsubscribe_page;
mod update;
mod web;

use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::translate::{fill, gettext};

use mailrs_client::settings::Settings;

/// The ID this copy registers on the bus and names its desktop file and
/// icon by. Flathub asks for one ending in the repository's name, and
/// a Flatpak may own only names under its own ID, so the Flatpak is
/// `io.github.c9dev.penguin-mail` while every other package keeps the ID
/// people's launchers, login items and mail handlers already name.
/// `scripts/stage.sh` installs the files under the same ID.
pub const APP_ID: &str = if cfg!(feature = "packaging-flatpak") {
    "io.github.c9dev.penguin-mail"
} else {
    "io.github.c9dev.PenguinMail"
};

/// The demo's own ID, so `--demo` runs beside a real copy. It sits under
/// `APP_ID`, as a Flatpak requires of every name it owns.
const DEMO_ID: &str = if cfg!(feature = "packaging-flatpak") {
    "io.github.c9dev.penguin-mail.Demo"
} else {
    "io.github.c9dev.PenguinMail.Demo"
};

/// Turns on Preferences' switch for the native Mac windows in a demo's
/// own preferences. Only builds with the native windows know it, and
/// only beside `--demo`: anywhere else it would write the person's.
const NATIVE_WINDOW: &str = "--native-window";

/// Whether this build takes `arg` as a start option, in a launch that
/// is a `demo` or not.
fn known_option(arg: &str, demo: bool) -> bool {
    matches!(arg, "--background" | "--demo" | "--compose")
        || (cfg!(all(target_os = "macos", feature = "native-mac")) && demo && arg == NATIVE_WINDOW)
}

/// The first option in `args`, after the program's name, that this
/// build does not take. `-Embedding` counts only for a toast's launch.
fn unknown_option(args: &[String], embedded: bool) -> Option<&String> {
    let demo = args.iter().any(|a| a == "--demo");
    args.iter()
        .skip(1)
        .find(|a| a.starts_with('-') && !(embedded && *a == "-Embedding") && !known_option(a, demo))
}

fn usage() -> String {
    let usage = gettext(
        "Usage: penguin-mail [--background] [--demo] [--compose [mailto:ADDRESS]] [FILE.ics]

  --version      print the version and quit
  --background   start in the tray without opening a window
  --demo         open sample mail in a throwaway store; nothing syncs
  --compose      open a new message, addressed to ADDRESS when given
  mailto:...     the same as --compose mailto:...
  FILE.ics       open a calendar file, to add its events to a calendar",
    );
    #[cfg(all(target_os = "macos", feature = "native-mac"))]
    let usage = format!(
        "{usage}\n{}",
        gettext("  --native-window  with --demo, open the demo in the new Mac window")
    );
    usage
}

/// A setenv the C runtime itself sees: Rust's env API writes only the
/// Win32 environment block, while libraries reading plain getenv — pango
/// for its backend choice, fontconfig for its config — snapshot the C
/// runtime's own table before main runs. `_wputenv_s` updates that table;
/// `set_var` still runs so children see the variable too.
#[cfg(target_os = "windows")]
fn putenv(name: &str, value: impl AsRef<std::ffi::OsStr>) {
    use std::os::windows::ffi::OsStrExt;
    unsafe { std::env::set_var(name, &value) };
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let value: Vec<u16> = value.as_ref().encode_wide().chain([0]).collect();
    unsafe { libc::wputenv_s(name.as_ptr(), value.as_ptr()) };
}

/// Release builds link without a console, so a copy launched from the
/// Start Menu or Explorer owns none. One launched from a terminal
/// should still show `--version`, usage and the logs, so when a std
/// handle came in null — the GUI case — it is pointed at the parent's
/// console. Handles the launch did inherit (a shell's own, or the
/// pipes an MCP server speaks on) are left as they are.
#[cfg(target_os = "windows")]
fn attach_parent_console() {
    use windows::Win32::Foundation::GENERIC_ACCESS_RIGHTS;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };
    use windows::core::w;

    const CONSOLE: &[STD_HANDLE] = &[STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
    unsafe {
        if CONSOLE.iter().all(|&h| GetStdHandle(h).is_ok()) {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return;
        }
        let Ok(conout) = CreateFileW(
            w!("CONOUT$"),
            GENERIC_ACCESS_RIGHTS(0x8000_0000 | 0x4000_0000).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) else {
            return;
        };
        for &handle in CONSOLE {
            if GetStdHandle(handle).is_err() {
                let _ = SetStdHandle(handle, conout);
            }
        }
    }
}

fn main() -> glib::ExitCode {
    // glibc gives each thread that allocates its own arena and keeps what a
    // burst of work freed in it. Two arenas hold about 35 MB less after a
    // large first sync, at the same sync speed. It must run before any
    // thread starts.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only sets an allocator tunable, and no other thread
    // exists yet.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
    // Automatic mode prints times in GNOME's own clock. Naming the
    // reader comes first, so no time is printed without it; GIO is
    // asked only when the first one is.
    clock_format::follow_gnome();
    #[cfg(target_os = "windows")]
    attach_parent_console();
    // GLib's cache folder on Windows is Internet Explorer's INetCache, which
    // Disk Cleanup and "delete browsing data" empty, downloaded updates
    // included. The app's caches live in its own folder instead.
    #[cfg(target_os = "windows")]
    if std::env::var_os("XDG_CACHE_HOME").is_none()
        && let Some(local) = mailrs_client::exe::local_data()
    {
        putenv("XDG_CACHE_HOME", local.join("cache"));
    }
    // The installer's AppMutex names this; the handle lives until exit.
    #[cfg(target_os = "windows")]
    let _running = unsafe {
        windows::Win32::System::Threading::CreateMutexW(
            None,
            false,
            windows::core::w!("PenguinMailRunning"),
        )
    };
    #[cfg(feature = "packaging-appimage")]
    mailrs_client::appimage::prepare().expect("could not prepare the AppImage");
    #[cfg(target_os = "macos")]
    bundle::prepare().expect("could not prepare the application bundle");
    // On macOS this has to come before GTK starts; see `web`.
    web::prepare();
    // The win32 fontmap cannot satisfy color font descriptions; fontconfig
    // can. Pango reads the variable with plain getenv, which a Rust
    // set_var never reaches — its snapshot was taken before main ran —
    // so the C runtime's own _wputenv_s writes it.
    #[cfg(target_os = "windows")]
    if std::env::var_os("PANGOCAIRO_BACKEND").is_none() {
        putenv("PANGOCAIRO_BACKEND", "fc");
    }
    // Packaged builds ship fontconfig's etc/fonts beside bin/; builds with
    // a compiled-in config path look only there unless FONTCONFIG_PATH
    // names this tree instead. Pointing at the packaged copy only when it
    // exists keeps a dev build on its own config.
    #[cfg(target_os = "windows")]
    if std::env::var_os("FONTCONFIG_PATH").is_none()
        && let Some(fonts) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|bin| bin.join("../etc/fonts")))
            .filter(|dir| dir.join("fonts.conf").is_file())
    {
        putenv("FONTCONFIG_PATH", fonts.as_os_str());
    }
    #[cfg(all(target_os = "macos", debug_assertions))]
    drive::from_env();
    // The assistant and the contact photos keep their files where GLib
    // says, which on Windows is not where the `dirs` crate says. GLib
    // reads the cache folder once, so this comes after it is set above.
    mailrs_client::folders::use_these(mailrs_client::folders::Folders {
        cache: glib::user_cache_dir(),
        config: glib::user_config_dir(),
        data: glib::user_data_dir(),
        home: glib::home_dir(),
    });
    // async-imap logs passwords and mail at trace level; `quiet` drops
    // those lines whatever RUST_LOG says.
    tracing_subscriber::util::SubscriberInitExt::init(mailrs_imap::quiet(
        tracing_subscriber::fmt()
            .with_writer(logging::Writer {
                details: logging::details(),
            })
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                    // zbus warns when a portal request object has gone
                    // before its property cache fills, which is every
                    // request that answers quickly; the call itself
                    // still succeeds.
                    tracing_subscriber::EnvFilter::new(
                        "warn,penguin_mail=info,mailrs_client=info,mailrs_sync=info,zbus::proxy=error",
                    )
                }),
            )
            .finish(),
    ));
    // A panic inside a GTK callback cannot unwind through C, so the
    // process aborts right after the hook runs. The default hook writes
    // to standard error alone, and a packaged copy's standard error goes
    // nowhere, so the message and where it came from go to the log first.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(
            %info,
            backtrace = %std::backtrace::Backtrace::force_capture(),
            "the app panicked"
        );
        default_hook(info);
    }));
    // A repeating event with no zone repeats in the computer's. Reading
    // that zone once here keeps the file reads off the calendar's first
    // expansion.
    mailrs_domain::calendar::local::zone();
    // `std::env::args` panics on an argument that is not UTF-8, such as a
    // calendar file's name in an old encoding. The flags read the lossy
    // copy; the file keeps its bytes.
    let raw_args: Vec<OsString> = std::env::args_os().collect();
    let args: Vec<String> = raw_args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // Claude Code starts this binary as the assistant's MCP server. It only
    // relays tool calls to the running window, so it needs no GTK.
    // `--mcp` is the same relay for outside AI tools, which find the app's
    // standing socket themselves.
    let flag = args.get(1).map(String::as_str);
    if matches!(flag, Some("--mcp-bridge" | "--mcp")) {
        let socket = match (flag, args.get(2)) {
            (Some("--mcp"), _) => mailrs_ai::bridge::mcp_socket(),
            (_, Some(socket)) => Some(std::path::PathBuf::from(socket)),
            _ => None,
        };
        let Some(socket) = socket else {
            eprintln!("--mcp-bridge needs a socket path, and --mcp a runtime folder of your own");
            return glib::ExitCode::FAILURE;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a tokio runtime starts");
        return match runtime.block_on(mailrs_ai::bridge::run_mcp_stdio(&socket)) {
            Ok(()) => glib::ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("mcp bridge: {err}");
                glib::ExitCode::FAILURE
            }
        };
    }
    // The language is the one preference read before the window exists,
    // because every word after this point has to come out in it. A demo
    // keeps its own throwaway preferences, but not this one: it is the
    // person's own copy of the app they are looking at. The bridge above
    // runs on every one of Claude Code's turns and says nothing a person
    // reads, so it starts without reading the preferences at all.
    let early = Settings::load(&Settings::default_path());
    mailrs_client::language::bind(&early.language);
    // So is the renderer: the web engine reads its environment when its
    // first process starts, and GTK its own before any window.
    #[cfg(target_os = "linux")]
    if early.software_rendering {
        web::draw_without_gpu();
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", usage());
        return glib::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version") {
        println!("penguin-mail {}", env!("CARGO_PKG_VERSION"));
        return glib::ExitCode::SUCCESS;
    }
    // Windows starts the program with `-Embedding` to deliver a click on a
    // toast, after the app has quit. The click itself arrives through the
    // COM class `notifications` registers.
    let embedded = cfg!(windows) && args.iter().any(|a| a == "-Embedding");
    if let Some(unknown) = unknown_option(&args, embedded) {
        let line = fill(
            &gettext("penguin-mail: unknown option {option}"),
            &[("option", unknown)],
        );
        eprintln!("{line}\n\n{}", usage());
        return glib::ExitCode::FAILURE;
    }
    // `Some("")` opens a blank message; `Some(rest)` is what follows `mailto:`.
    let compose = args
        .iter()
        .find_map(|a| a.strip_prefix("mailto:").map(str::to_string))
        .or_else(|| args.iter().any(|a| a == "--compose").then(String::new));
    let file = std::env::current_dir()
        .ok()
        .and_then(|here| named_file(&raw_args, &here));
    let demo = args.iter().any(|a| a == "--demo");
    // The demo's preferences go with its folder at quit, so this is how
    // a demo starts in the native windows, and how Restart Now brings
    // one back in them.
    #[cfg(all(target_os = "macos", feature = "native-mac"))]
    let native_window = demo && args.iter().any(|a| a == NATIVE_WINDOW);
    // A toast click opens its own window, so the start has none of its own.
    let background = embedded || args.iter().any(|a| a == "--background");
    if !demo {
        old_id::carry_over_on_start();
        // A demo keeps its own preferences; its window applies them.
        mailrs_client::booking_reader::apply(&early, false);
    }

    // Wayland and X11 name the window after the program; matching the
    // desktop entry lets the dock show the right icon.
    glib::set_prgname(Some(if demo { DEMO_ID } else { APP_ID }));
    #[cfg(target_os = "macos")]
    glib::set_application_name(&gettext("Penguin Mail"));
    // Linux starts GTK only when a window is needed. macOS needs
    // GtkApplication to own the native menu and route its actions.
    #[cfg(target_os = "macos")]
    let gio_app: gio::Application = gtk::Application::builder()
        .application_id(if demo { DEMO_ID } else { APP_ID })
        .build()
        .upcast();
    #[cfg(not(target_os = "macos"))]
    let gio_app = gio::Application::builder()
        .application_id(if demo { DEMO_ID } else { APP_ID })
        .build();
    // A second launch with --compose or a calendar file hands the request
    // to the running copy; the check waits until the handlers below are
    // connected, since registering emits `startup` for a copy that turns
    // out to be the first.
    let handoff = compose
        .as_ref()
        .map(|to| ("compose-to", to.to_variant()))
        .or_else(|| {
            file.as_ref().map(|file| {
                let action = match file.kind {
                    FileKind::Calendar => "open-calendar-file",
                    FileKind::Mail => "open-mail-file",
                };
                (action, file.path.to_variant())
            })
        });
    let state: Rc<RefCell<Option<Rc<app::App>>>> = Rc::new(RefCell::new(None));
    let started = Rc::clone(&state);
    let finished = Rc::clone(&state);
    gio_app.connect_startup(move |gio_app| {
        gio::resources_register_include!("penguin-mail.gresource")
            .expect("the resources are built into the binary");
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        glib::timeout_add_seconds_local(30, || {
            // SAFETY: malloc_trim only hands free pages back to the system.
            unsafe { libc::malloc_trim(0) };
            glib::ControlFlow::Continue
        });
        #[cfg(feature = "packaging-appimage")]
        if let sandbox @ (mailrs_client::appimage::Sandbox::Missing
        | mailrs_client::appimage::Sandbox::Blocked { .. }) = mailrs_client::appimage::sandbox()
        {
            ui::sandbox_setup::present(gio_app, &sandbox);
            return;
        }
        // Composers and other separate windows have no Cmd+W of their own. The
        // action closes the focused one through its close request, so a draft
        // still saves. The main window's own chord takes the key first.
        #[cfg(target_os = "macos")]
        if let Some(app) = gio_app.downcast_ref::<gtk::Application>() {
            app.set_accels_for_action("window.close", &["<Primary>w"]);
            // The Mac text-editing keys, in every window's text fields.
            app.connect_window_added(|_, window| ui::mac_text_keys_install(window));
        }
        match mailrs_client::core::Core::open(demo) {
            Ok(core) => {
                let app = app::App::new(gio_app, core, background, compose.clone(), file.clone());
                // The main loop has not run yet, so the bridge hears every
                // event the app does.
                #[cfg(all(target_os = "macos", feature = "native-mac"))]
                {
                    // Saved where this run keeps its preferences, so
                    // Preferences shows the switch on, and a demo writes
                    // only its own folder.
                    if native_window {
                        app.change_settings(mailrs_client::settings::Change::NativeMacWindow(true));
                    }
                    native::start(&app);
                }
                *started.borrow_mut() = Some(app);
            }
            Err(err) => {
                let report = err
                    .downcast_ref::<mailrs_client::core::StoreNotUpdated>()
                    .is_some();
                show_fatal(gio_app, &format!("{err:#}"), report)
            }
        }
    });
    gio_app.connect_activate(move |_| {
        if let Some(app) = state.borrow().as_ref() {
            app.activate();
        }
    });
    if let Some((action, parameter)) = &handoff
        && gio_app.register(gio::Cancellable::NONE).is_ok()
        && gio_app.is_remote()
    {
        gio_app.activate_action(action, Some(parameter));
        return glib::ExitCode::SUCCESS;
    }
    let code = gio_app.run_with_args(&args[..1]);
    // The MCP servers live in a static, which nothing drops, and a stdio
    // server would outlive the app without this.
    match finished.borrow().as_ref() {
        Some(app) => {
            app.before_leaving();
            // Only the copy that ran the app; one that handed its launch to
            // it leaves the files that copy runs from.
            #[cfg(feature = "packaging-appimage")]
            mailrs_client::appimage::leave();
        }
        None => mailrs_client::assistant::sources::mcp::registry().stop_all(),
    }
    code
}

/// The file the desktop asked this launch to open, and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedFile {
    pub kind: FileKind,
    pub path: std::path::PathBuf,
}

/// What a file handed to the app holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Calendar,
    Mail,
}

/// The file the desktop asked this launch to open: the first argument
/// that is neither a flag nor a `mailto:` link, as a path or as the
/// `file://` URI Files passes for `%u`. A relative path is taken from
/// `here`, the folder the launch started in, since a copy already running
/// would read it from its own. The argument's bytes are kept as they are,
/// so a name that is not UTF-8 still opens.
fn named_file(args: &[OsString], here: &std::path::Path) -> Option<NamedFile> {
    let named = args.iter().skip(1).find(|a| {
        let a = a.to_string_lossy();
        !a.starts_with('-') && !a.starts_with("mailto:")
    })?;
    let path = match named.to_str().filter(|n| n.starts_with("file://")) {
        Some(uri) => gio::File::for_uri(uri).path()?,
        None => std::path::PathBuf::from(named),
    };
    let path = here.join(path);
    Some(NamedFile {
        kind: file_kind(&path),
        path,
    })
}

/// What `path` holds: `.ics` and `.eml` say so by name; otherwise a file
/// whose first bytes, after a byte-order mark and any white space, are
/// `BEGIN:VCALENDAR` in any case is a calendar, and anything else is
/// mail, since the desktop hands over only the types the entry names.
pub fn file_kind(path: &std::path::Path) -> FileKind {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("ics") => return FileKind::Calendar,
        Some("eml") => return FileKind::Mail,
        _ => {}
    }
    let mut head = [0u8; 512];
    let read = std::fs::File::open(path)
        .and_then(|mut file| std::io::Read::read(&mut file, &mut head))
        .unwrap_or(0);
    let head = &head[..read];
    let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    let start = head
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(head.len());
    let calendar = head[start..]
        .get(..b"BEGIN:VCALENDAR".len())
        .is_some_and(|first| first.eq_ignore_ascii_case(b"BEGIN:VCALENDAR"));
    match calendar {
        true => FileKind::Calendar,
        false => FileKind::Mail,
    }
}

/// The file in the `open-calendar-file` or `open-mail-file` action's
/// parameter, a byte string so a path that is not UTF-8 arrives whole.
fn path_from_variant(parameter: &glib::Variant) -> Option<std::path::PathBuf> {
    parameter.get::<std::path::PathBuf>()
}

/// Starts GTK and libadwaita and loads the app's icons and stylesheet.
/// Safe to call more than once.
// windows-gnu's clippy misses that the initializer is already const.
#[cfg_attr(windows, allow(clippy::missing_const_for_thread_local))]
pub fn ensure_gtk() {
    // GtkApplication may have started GTK before our resources were
    // registered, so GTK being initialized does not mean our style is.
    thread_local! {
        static STYLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if STYLED.replace(true) {
        return;
    }
    gtk::init().expect("GTK starts on this display");
    adw::init().expect("libadwaita starts");
    #[cfg(feature = "packaging-appimage")]
    if let Some(context) = webkit::WebContext::default() {
        context.add_path_to_sandbox(
            mailrs_client::appimage::root().expect("AppImage root is configured"),
            true,
        );
    }
    if let Some(display) = gdk::Display::default() {
        let icons = gtk::IconTheme::for_display(&display);
        icons.add_resource_path("/io/github/c9dev/PenguinMail/icons");
        icon_theme::apply(&Settings::load(&Settings::default_path()).icon_style);
        let css = gtk::CssProvider::new();
        css.load_from_resource("/io/github/c9dev/PenguinMail/style.css");
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        // The view colour style.css gives the windows, under the name
        // libadwaita gives its own, so the conversation page can ask
        // which colour is in force: the app's, or a GTK theme's loaded
        // over it through the person's stylesheet (`ui::theme_page_colors`).
        // A name is one colour for the whole display, so it follows the
        // color scheme here.
        let surfaces = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &display,
            &surfaces,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let name_view = move |style: &adw::StyleManager| {
            let view = ui::OWN_VIEW_COLORS[usize::from(style.is_dark())];
            surfaces.load_from_string(&format!("@define-color view_bg_color {view};"));
        };
        let style = adw::StyleManager::default();
        name_view(&style);
        style.connect_dark_notify(name_view);
        #[cfg(target_os = "macos")]
        {
            let css = gtk::CssProvider::new();
            css.load_from_string(include_str!("../data/macos.css"));
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    }
    gtk::Window::set_default_icon_name(APP_ID);
}

/// A window that explains why Penguin Mail could not start. With `report`,
/// it links to the page where a problem is reported.
fn show_fatal(gio_app: &gio::Application, message: &str, report: bool) {
    ensure_gtk();
    let hold = gio_app.hold();
    let page = adw::StatusPage::builder()
        .icon_name("dialog-warning-symbolic")
        .title(gettext("Penguin Mail Could Not Start"))
        .description(glib::markup_escape_text(message).as_str())
        .build();
    if report {
        let link = gtk::LinkButton::builder()
            .label(gettext("Report a Problem"))
            .uri(format!("{}/issues/new/choose", ui::about::REPOSITORY))
            .halign(gtk::Align::Center)
            .build();
        page.set_child(Some(&link));
    }
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&page));
    let window = adw::Window::builder()
        .title(gettext("Penguin Mail"))
        .default_width(560)
        .default_height(420)
        .content(&toolbar)
        .build();
    ui::window::track_dark_class(&window);
    let quit = gio_app.clone();
    window.connect_destroy(move |_| {
        let _ = &hold;
        quit.quit();
    });
    window.present();
}

/// `mailrs_client::packaging` reads the package kind from its own cargo
/// features, which this crate's features of the same name turn on. One
/// that stopped doing so would build a package that takes itself for a
/// plain build, so that build fails here instead.
const _: () = {
    use mailrs_client::packaging::{BUILT_FOR, Packaging};
    assert!(cfg!(feature = "packaging-appimage") == matches!(BUILT_FOR, Packaging::AppImage));
    assert!(cfg!(feature = "packaging-arch") == matches!(BUILT_FOR, Packaging::Arch));
    assert!(cfg!(feature = "packaging-debian") == matches!(BUILT_FOR, Packaging::Debian));
    assert!(cfg!(feature = "packaging-flatpak") == matches!(BUILT_FOR, Packaging::Flatpak));
    assert!(cfg!(feature = "packaging-nix") == matches!(BUILT_FOR, Packaging::Nix));
    assert!(cfg!(feature = "packaging-rpm") == matches!(BUILT_FOR, Packaging::Rpm));
    assert!(cfg!(feature = "packaging-snap") == matches!(BUILT_FOR, Packaging::Snap));
};

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    #[cfg(unix)]
    use super::path_from_variant;
    use super::{
        FileKind, NATIVE_WINDOW, NamedFile, file_kind, known_option, named_file, unknown_option,
        usage,
    };

    fn args(list: &[&str]) -> Vec<OsString> {
        std::iter::once("penguin-mail")
            .chain(list.iter().copied())
            .map(OsString::from)
            .collect()
    }

    /// The folder the launch was typed in.
    const HERE: &str = "/home/ann/Downloads";

    fn file(list: &[&str]) -> Option<NamedFile> {
        named_file(&args(list), Path::new(HERE))
    }

    fn named(kind: FileKind, path: &str) -> Option<NamedFile> {
        Some(NamedFile {
            kind,
            path: PathBuf::from(path),
        })
    }

    #[test]
    fn files_hands_over_a_calendar_file_as_a_path_or_a_uri() {
        let path = named(FileKind::Calendar, "/tmp/my ticket.ics");
        assert_eq!(file(&["/tmp/my ticket.ics"]), path);
        assert_eq!(file(&["file:///tmp/my%20ticket.ics"]), path);
    }

    #[test]
    fn files_hands_over_a_mail_file_as_a_path_or_a_uri() {
        let path = named(FileKind::Mail, "/tmp/fwd.eml");
        assert_eq!(file(&["/tmp/fwd.eml"]), path);
        assert_eq!(file(&["file:///tmp/fwd.eml"]), path);
    }

    #[test]
    fn a_file_is_told_by_its_extension_then_by_its_first_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let ics = dir.path().join("a.ics");
        std::fs::write(&ics, "x").unwrap();
        let eml = dir.path().join("a.eml");
        std::fs::write(&eml, "x").unwrap();
        let cal = dir.path().join("ticket");
        std::fs::write(&cal, "\n\nBEGIN:VCALENDAR\n").unwrap();
        let mail = dir.path().join("message");
        std::fs::write(&mail, "From: a@example.com\n").unwrap();
        assert_eq!(file_kind(&ics), FileKind::Calendar);
        assert_eq!(file_kind(&eml), FileKind::Mail);
        assert_eq!(file_kind(&cal), FileKind::Calendar);
        assert_eq!(file_kind(&mail), FileKind::Mail);
        assert_eq!(file_kind(&dir.path().join("missing")), FileKind::Mail);
        // Outlook writes a byte-order mark first, and RFC 5545 names are
        // case-insensitive.
        let bom = dir.path().join("invite.ical");
        std::fs::write(&bom, b"\xef\xbb\xbfBEGIN:VCALENDAR\r\n").unwrap();
        assert_eq!(file_kind(&bom), FileKind::Calendar);
        let lower = dir.path().join("booking");
        std::fs::write(&lower, "begin:vcalendar\n").unwrap();
        assert_eq!(file_kind(&lower), FileKind::Calendar);
    }

    #[test]
    fn a_relative_calendar_file_is_found_from_where_the_launch_was_typed() {
        // The running copy opens the path from its own folder, so a bare
        // name would point at a file that is not there.
        assert_eq!(
            file(&["invite.ics"]),
            named(FileKind::Calendar, "/home/ann/Downloads/invite.ics")
        );
        assert_eq!(
            file(&["./trips/invite.ics"]),
            named(FileKind::Calendar, "/home/ann/Downloads/trips/invite.ics")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_calendar_file_whose_name_is_not_utf8_reaches_the_running_copy_unchanged() {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"/tmp/f\xe9rias.ics");
        let mut list = args(&[]);
        list.push(name.to_os_string());
        let file = named_file(&list, Path::new(HERE)).expect("a calendar file");
        assert_eq!(file.kind, FileKind::Calendar);
        let path = file.path;
        assert_eq!(path.as_os_str(), name);
        let handed = gtk::glib::prelude::ToVariant::to_variant(&path);
        assert_eq!(path_from_variant(&handed), Some(path));
    }

    #[test]
    fn flags_and_mail_links_are_no_file() {
        assert_eq!(file(&[]), None);
        assert_eq!(file(&["--background", "--demo"]), None);
        assert_eq!(file(&["mailto:ann@example.com"]), None);
        assert_eq!(file(&["--compose", "mailto:ann@example.com"]), None);
    }

    #[test]
    fn the_native_window_option_exists_only_where_the_native_windows_do() {
        let native = cfg!(all(target_os = "macos", feature = "native-mac"));
        assert_eq!(known_option(NATIVE_WINDOW, true), native);
        assert!(!known_option(NATIVE_WINDOW, false));
        assert_eq!(usage().contains(NATIVE_WINDOW), native);
        for known in ["--background", "--demo", "--compose"] {
            assert!(known_option(known, false), "{known}");
        }
        assert!(!known_option("--native", true));
    }

    #[test]
    fn the_native_window_option_goes_only_with_the_demo() {
        // Outside the demo it would turn the switch on in the person's own
        // preferences, so it is refused there as any unknown option is.
        let native = cfg!(all(target_os = "macos", feature = "native-mac"));
        let words = |list: &[&str]| -> Vec<String> {
            std::iter::once("penguin-mail")
                .chain(list.iter().copied())
                .map(String::from)
                .collect()
        };
        let alone = words(&[NATIVE_WINDOW]);
        assert_eq!(
            unknown_option(&alone, false).map(String::as_str),
            Some(NATIVE_WINDOW)
        );
        let with_demo = words(&["--demo", NATIVE_WINDOW]);
        let refused = unknown_option(&with_demo, false).map(String::as_str);
        assert_eq!(refused, (!native).then_some(NATIVE_WINDOW));
        let before_demo = words(&[NATIVE_WINDOW, "--demo"]);
        let refused = unknown_option(&before_demo, false).map(String::as_str);
        assert_eq!(refused, (!native).then_some(NATIVE_WINDOW));
    }
}
