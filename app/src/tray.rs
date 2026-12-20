//! The StatusNotifierItem shown by Ubuntu's AppIndicator extension.

use crate::APP_ID;
use gtk::{gdk, glib, prelude::*};
use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, fill_plural, gettext};

#[derive(Clone, Debug, PartialEq)]
pub enum TrayCommand {
    ReadAll,
    Toggle,
    Open,
    /// Show the window on this account's inbox.
    OpenInbox(AccountId),
    Compose,
    Check,
    CheckForUpdates,
    InstallUpdate,
    WhatsNew,
    Quit,
}

/// What the tray says it is holding. A screen reader reads the title, so
/// the count is a sentence rather than a number beside a word.
fn summary(unread: i64) -> String {
    match unread {
        ..=0 => gettext("No unread mail"),
        n => fill_plural(
            "{count} unread message",
            "{count} unread messages",
            n as usize,
            &[("count", &n.to_string())],
        ),
    }
}

/// One account's line in the tray menu. The count sat two spaces after
/// the address, which reads out as a bare number.
fn account_line(email: &str, unread: i64) -> String {
    match unread {
        ..=0 => email.to_string(),
        n => fill_plural(
            "{account}, {count} unread message",
            "{account}, {count} unread messages",
            n as usize,
            &[("account", email), ("count", &n.to_string())],
        ),
    }
}

/// One account's unread INBOX count, with what the tray needs to name it
/// and to open it.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountUnread {
    pub id: AccountId,
    pub email: String,
    pub unread: i64,
}

/// A line above the menu's separator.
#[derive(Debug, PartialEq)]
enum AccountLine {
    /// An account with unread mail; choosing it opens that inbox.
    Unread { id: AccountId, label: String },
    /// Nothing is unread anywhere.
    NoUnread(String),
}

/// The lines above the separator: the accounts with unread mail in the
/// order given, or one line saying there is none. No accounts, no lines.
fn account_lines(accounts: &[AccountUnread]) -> Vec<AccountLine> {
    if accounts.is_empty() {
        return Vec::new();
    }
    let lines: Vec<AccountLine> = accounts
        .iter()
        .filter(|a| a.unread > 0)
        .map(|a| AccountLine::Unread {
            id: a.id,
            label: account_line(&a.email, a.unread),
        })
        .collect();
    if lines.is_empty() {
        vec![AccountLine::NoUnread(summary(0))]
    } else {
        lines
    }
}

pub struct MailTray {
    pub unread: i64,
    /// Draw the unread count beside the icon.
    pub show_count: bool,
    /// Each account's id, address and unread INBOX count.
    pub accounts: Vec<AccountUnread>,
    pub commands: async_channel::Sender<TrayCommand>,
    /// This copy can update itself, so the menu offers a check.
    pub can_update: bool,
    /// A newer release waiting to be installed.
    pub update: Option<String>,
    /// Where the installed icons are when the host may not search there;
    /// see `installed_icons`.
    pub icon_theme_path: String,
    /// The hatted mark at each size while a holiday is on; it takes the
    /// place of the themed icon, and none leaves the usual ones.
    pub season: Vec<ksni::Icon>,
}

/// The icon folder of the install this program runs from, for a host
/// that does not search it, or nothing. A snap's icons are not on the
/// host's search path, and without them the host draws a blank. A
/// Flatpak's are exported to the host's theme, and its /app path means
/// nothing to the host, so it names none.
pub fn installed_icons() -> String {
    mailrs_client::exe::path()
        .map(|exe| icon_theme_path(mailrs_client::packaging::BUILT_FOR, &exe))
        .unwrap_or_default()
}

/// A Flatpak names no folder: `/app/share/icons` does not exist on the
/// host, and the AppIndicator extension then draws "..." without trying
/// its own theme. The Flatpak exports every icon named after its app ID,
/// so the host finds them by name.
fn icon_theme_path(
    packaging: mailrs_client::packaging::Packaging,
    exe: &std::path::Path,
) -> String {
    if packaging == mailrs_client::packaging::Packaging::Flatpak {
        return String::new();
    }
    icons_beside(exe)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// share/icons beside the bin folder holding `exe`, when the tray's
/// glyph is installed there.
fn icons_beside(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let icons = exe.parent()?.parent()?.join("share/icons");
    let glyph = format!("hicolor/symbolic/apps/{APP_ID}-unread-symbolic.svg");
    icons.join(glyph).is_file().then_some(icons)
}

/// The tray's unread colour icon at each size, set once by
/// `load_pixmaps` on the GTK thread. A host that finds no icon by name
/// draws these; the name stays first for hosts that do.
static PIXMAPS: std::sync::OnceLock<Vec<ksni::Icon>> = std::sync::OnceLock::new();

const UNREAD: [&[u8]; 5] = [
    include_bytes!("../data/tray/unread-16.png"),
    include_bytes!("../data/tray/unread-22.png"),
    include_bytes!("../data/tray/unread-24.png"),
    include_bytes!("../data/tray/unread-32.png"),
    include_bytes!("../data/tray/unread-48.png"),
];

/// Decodes the bundled PNGs; call on the GTK thread before the tray starts.
pub fn load_pixmaps() {
    PIXMAPS.get_or_init(|| pixmaps(&UNREAD));
}

fn pixmaps(pngs: &[&'static [u8]]) -> Vec<ksni::Icon> {
    pngs.iter()
        .filter_map(|png| gdk::Texture::from_bytes(&glib::Bytes::from_static(png)).ok())
        .map(|texture| pixmap(&texture))
        .collect()
}

/// One texture as a pixmap a host can draw.
pub fn pixmap(texture: &gdk::Texture) -> ksni::Icon {
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (rgba, stride) = downloader.download_bytes();
    let (width, height) = (texture.width(), texture.height());
    ksni::Icon {
        width,
        height,
        data: argb(&rgba, width as usize, height as usize, stride),
    }
}

/// The hatted mark with the unread dot on it. The hat sits top right, so
/// the dot goes bottom right, the orange of the plain unread icon.
fn with_dot(icon: &ksni::Icon) -> ksni::Icon {
    let (w, h) = (icon.width as f32, icon.height as f32);
    let (cx, cy, r) = (w * 0.8, h * 0.8, w * 0.17);
    let mut data = icon.data.clone();
    for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (
            (i as i32 % icon.width) as f32 + 0.5,
            (i as i32 / icon.width) as f32 + 0.5,
        );
        // Edge pixels take a share of the dot by how far inside they are.
        let cover = (r - (x - cx).hypot(y - cy) + 0.5).clamp(0.0, 1.0);
        if cover == 0.0 {
            continue;
        }
        let under = f32::from(px[0]) / 255.0;
        let out = cover + under * (1.0 - cover);
        for (c, dot) in px[1..].iter_mut().zip([235.0, 118.0, 37.0]) {
            *c = ((dot * cover + f32::from(*c) * under * (1.0 - cover)) / out).round() as u8;
        }
        px[0] = (out * 255.0).round() as u8;
    }
    ksni::Icon {
        width: icon.width,
        height: icon.height,
        data,
    }
}

/// Straight RGBA rows (`stride` bytes apart) as the `[a, r, g, b]`
/// bytes a StatusNotifierItem pixmap carries.
fn argb(rgba: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    (0..height)
        .flat_map(|y| rgba[y * stride..y * stride + width * 4].as_chunks::<4>().0)
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect()
}

/// The text beside the icon for `unread`: the count, held to four
/// characters, and nothing when nothing is unread.
fn label(unread: i64) -> String {
    match unread {
        ..=0 => String::new(),
        1..=999 => unread.to_string(),
        _ => "999+".into(),
    }
}

/// One row of the tray menu, drawn from the same state on every shell.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow {
    /// A row that sends `command` when chosen.
    Item {
        label: String,
        enabled: bool,
        command: TrayCommand,
    },
    /// A greyed row that sends nothing, like "No unread mail".
    Disabled {
        label: String,
    },
    Separator,
}

/// The handle `App::tray` holds: on Linux the StatusNotifierItem's, on
/// Windows the notification-area icon's. Both take `update` closures.
#[cfg(not(windows))]
pub type Handle = ksni::Handle<MailTray>;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{Handle, remove, spawn};

impl MailTray {
    fn send(&self, command: TrayCommand) {
        let _ = self.commands.try_send(command);
    }

    fn summary(&self) -> String {
        summary(self.unread)
    }

    fn shown_label(&self) -> String {
        if self.show_count {
            label(self.unread)
        } else {
            String::new()
        }
    }

    /// The full menu as platform-neutral rows, so the AppIndicator menu
    /// and the Windows context menu stay the same menu.
    pub fn menu_model(&self) -> Vec<MenuRow> {
        let mut rows: Vec<MenuRow> = account_lines(&self.accounts)
            .into_iter()
            .map(|line| match line {
                AccountLine::Unread { id, label } => MenuRow::Item {
                    label,
                    enabled: true,
                    command: TrayCommand::OpenInbox(id),
                },
                AccountLine::NoUnread(label) => MenuRow::Disabled { label },
            })
            .collect();
        if !rows.is_empty() {
            rows.push(MenuRow::Separator);
        }
        let item = |label: String, command: TrayCommand| MenuRow::Item {
            label,
            enabled: true,
            command,
        };
        rows.push(MenuRow::Item {
            label: gettext("Mark All as Read"),
            enabled: self.unread > 0,
            command: TrayCommand::ReadAll,
        });
        rows.push(item(gettext("Open Penguin Mail"), TrayCommand::Open));
        rows.push(item(gettext("New Message"), TrayCommand::Compose));
        rows.push(item(gettext("Check for Mail"), TrayCommand::Check));
        if let Some(version) = &self.update {
            rows.push(MenuRow::Separator);
            rows.push(item(
                fill(
                    &gettext("Install Update {version}"),
                    &[("version", version)],
                ),
                TrayCommand::InstallUpdate,
            ));
            rows.push(item(
                fill(&gettext("What's New in {version}"), &[("version", version)]),
                TrayCommand::WhatsNew,
            ));
        } else if self.can_update {
            rows.push(item(
                gettext("Check for Updates"),
                TrayCommand::CheckForUpdates,
            ));
        }
        rows.push(MenuRow::Separator);
        rows.push(item(gettext("Quit"), TrayCommand::Quit));
        rows
    }
}

impl ksni::Tray for MailTray {
    fn id(&self) -> String {
        APP_ID.into()
    }

    fn title(&self) -> String {
        fill(
            &gettext("Penguin Mail: {summary}"),
            &[("summary", &self.summary())],
        )
    }

    fn icon_theme_path(&self) -> String {
        self.icon_theme_path.clone()
    }

    /// Only the unread state sends a pixmap: Plasma reads it before the
    /// name, and the read state's themed glyph must follow the panel colour.
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        if !self.season.is_empty() {
            return if self.unread > 0 {
                self.season.iter().map(with_dot).collect()
            } else {
                self.season.clone()
            };
        }
        match (self.unread > 0, PIXMAPS.get()) {
            (true, Some(icons)) => icons.clone(),
            _ => Vec::new(),
        }
    }

    /// A complete color icon keeps the unread dot orange on hosts that
    /// recolor symbolic icons or omit overlays. The read icon follows the
    /// panel's foreground color.
    fn icon_name(&self) -> String {
        // A host draws a name it finds before a pixmap, so a holiday's hat
        // goes out with no name.
        if !self.season.is_empty() {
            return String::new();
        }
        match self.unread {
            ..=0 => format!("{APP_ID}-symbolic"),
            _ => format!("{APP_ID}-unread"),
        }
    }

    /// A host that shows the label reads it out as the item's name unless
    /// it has this, and a bare number says little.
    fn icon_accessible_desc(&self) -> String {
        self.title()
    }

    /// GNOME's AppIndicator extension and Ayatana panels draw this beside
    /// the icon at the panel's font size.
    fn x_ayatana_label(&self) -> String {
        self.shown_label()
    }

    fn x_ayatana_label_guide(&self) -> String {
        self.shown_label()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: fill(
                &gettext("Penguin Mail: {summary}"),
                &[("summary", &self.summary())],
            ),
            description: self
                .accounts
                .iter()
                .filter(|a| a.unread > 0)
                .map(|a| format!("{}: {}", a.email, a.unread))
                .collect::<Vec<_>>()
                .join("\n"),
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::Toggle);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};
        self.menu_model()
            .into_iter()
            .map(|row| match row {
                MenuRow::Item {
                    label,
                    enabled,
                    command,
                } => StandardItem {
                    label,
                    enabled,
                    activate: Box::new(move |tray: &mut Self| tray.send(command.clone())),
                    ..Default::default()
                }
                .into(),
                MenuRow::Disabled { label } => StandardItem {
                    label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuRow::Separator => MenuItem::Separator,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{AccountId, AccountLine, AccountUnread, account_line, account_lines, summary};

    fn tray(unread: i64) -> super::MailTray {
        let (commands, _received) = async_channel::unbounded();
        super::MailTray {
            unread,
            show_count: true,
            accounts: Vec::new(),
            commands,
            can_update: false,
            update: None,
            icon_theme_path: String::new(),
            season: Vec::new(),
        }
    }

    use ksni::Tray as _;

    fn hatted(unread: i64) -> super::MailTray {
        let mut tray = tray(unread);
        tray.season = vec![ksni::Icon {
            width: 16,
            height: 16,
            data: vec![255; 16 * 16 * 4],
        }];
        tray
    }

    /// Holiday hat and unread mail: the dot shows, in orange, away from the hat.
    #[test]
    fn a_hatted_icon_with_unread_mail_carries_the_dot() {
        let icon = &hatted(2).icon_pixmap()[0];
        let at = |x: usize, y: usize| &icon.data[(y * 16 + x) * 4..][..4];
        assert_eq!(at(13, 13), [255, 235, 118, 37]);
        assert_eq!(at(2, 2), [255, 255, 255, 255]);
    }

    #[test]
    fn a_hatted_icon_with_nothing_unread_has_no_dot() {
        assert_eq!(hatted(0).icon_pixmap()[0].data, vec![255; 16 * 16 * 4]);
    }

    /// The padding at the end of each row is left out, and each pixel
    /// goes from RGBA to the `[a, r, g, b]` a pixmap carries.
    #[test]
    fn a_padded_rgba_row_becomes_argb() {
        let rgba = [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9, 10, 11, 12, 13, 14, 15, 16, 17, 9, 9, 9, 9,
        ];
        assert_eq!(
            super::argb(&rgba, 2, 2, 12),
            [4, 1, 2, 3, 8, 5, 6, 7, 13, 10, 11, 12, 17, 14, 15, 16]
        );
    }

    /// Every bundled size decodes, in the size its file name says, and
    /// draws something.
    #[test]
    fn the_bundled_pngs_decode_at_every_size() {
        for set in [super::UNREAD] {
            let icons = super::pixmaps(&set);
            assert_eq!(
                icons.iter().map(|i| i.width).collect::<Vec<_>>(),
                [16, 22, 24, 32, 48]
            );
            for icon in icons {
                assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
                assert!(icon.data.as_chunks::<4>().0.iter().any(|p| p[0] > 0));
            }
        }
    }

    #[test]
    fn with_nothing_unread_the_tray_shows_the_plain_envelope_and_no_label() {
        use ksni::Tray;
        let tray = tray(0);
        assert_eq!(tray.icon_name(), format!("{}-symbolic", crate::APP_ID));
        assert_eq!(tray.overlay_icon_name(), "");
        assert_eq!(tray.x_ayatana_label(), "");
        assert_eq!(tray.x_ayatana_label_guide(), "");
        assert_eq!(tray.tool_tip().title, "Penguin Mail: No unread mail");
        assert_eq!(tray.icon_accessible_desc(), "Penguin Mail: No unread mail");
        assert!(tray.icon_pixmap().is_empty());
    }

    #[test]
    fn one_unread_message_puts_a_dot_on_the_envelope_and_1_beside_it() {
        use ksni::Tray;
        let tray = tray(1);
        assert_eq!(tray.icon_name(), format!("{}-unread", crate::APP_ID));
        assert_eq!(tray.overlay_icon_name(), "");
        assert_eq!(tray.x_ayatana_label(), "1");
        assert_eq!(tray.x_ayatana_label_guide(), "1");
        assert_eq!(tray.tool_tip().title, "Penguin Mail: 1 unread message");
        assert_eq!(
            tray.icon_accessible_desc(),
            "Penguin Mail: 1 unread message"
        );
        assert!(tray.icon_pixmap().is_empty());
    }

    #[test]
    fn icon_only_draws_the_dot_but_no_count() {
        use ksni::Tray;
        let mut tray = tray(7);
        tray.show_count = false;
        assert_eq!(tray.icon_name(), format!("{}-unread", crate::APP_ID));
        assert_eq!(tray.x_ayatana_label(), "");
        assert_eq!(tray.x_ayatana_label_guide(), "");
    }

    #[test]
    fn a_large_count_is_written_out_in_full() {
        use ksni::Tray;
        let tray = tray(120);
        assert_eq!(tray.icon_name(), format!("{}-unread", crate::APP_ID));
        assert_eq!(tray.x_ayatana_label(), "120");
        assert_eq!(tray.tool_tip().title, "Penguin Mail: 120 unread messages");
    }

    /// Reading everything takes the count off the panel: the label goes
    /// empty and the icon and tooltip are the ones with nothing unread.
    #[test]
    fn going_from_3_unread_to_none_clears_the_label_the_dot_and_the_count() {
        use ksni::Tray;
        let mut tray = tray(3);
        tray.accounts = vec![unread(1, "a@example.com", 3)];
        assert_eq!(tray.x_ayatana_label(), "3");
        assert_eq!(tray.tool_tip().description, "a@example.com: 3");
        assert_eq!(tray.overlay_icon_name(), "");
        tray.unread = 0;
        tray.accounts = vec![unread(1, "a@example.com", 0)];
        assert_eq!(tray.x_ayatana_label(), "");
        assert_eq!(tray.x_ayatana_label_guide(), "");
        assert_eq!(tray.icon_name(), format!("{}-symbolic", crate::APP_ID));
        assert_eq!(tray.overlay_icon_name(), "");
        assert_eq!(tray.tool_tip().title, "Penguin Mail: No unread mail");
        assert_eq!(tray.tool_tip().description, "");
        assert_eq!(tray.icon_accessible_desc(), "Penguin Mail: No unread mail");
    }

    /// Past 999 the label stops growing; the tooltip keeps the number.
    #[test]
    fn past_999_the_label_says_999_plus() {
        use ksni::Tray;
        let tray = tray(4321);
        assert_eq!(tray.x_ayatana_label(), "999+");
        assert_eq!(tray.tool_tip().title, "Penguin Mail: 4321 unread messages");
    }

    /// All three glyphs ship with the app, under the names the tray sends.
    #[test]
    fn the_tray_glyphs_are_in_the_icon_folder() {
        let apps =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/icons/scalable/apps");
        for name in [
            "io.github.c9dev.PenguinMail-symbolic",
            "io.github.c9dev.PenguinMail-unread-symbolic",
            "io.github.c9dev.PenguinMail-unread",
        ] {
            assert!(apps.join(format!("{name}.svg")).is_file(), "{name}");
        }
    }

    /// KDE's panel draws the tray's symbolic glyphs itself, and it recolours
    /// an icon only through the stylesheet named `current-color-scheme`.
    /// A glyph with a fixed fill stays near black on a dark panel. GTK
    /// recolours the same file its own way.
    #[test]
    fn the_symbolic_tray_glyphs_take_the_panels_color() {
        let apps =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/icons/scalable/apps");
        for name in [
            "io.github.c9dev.PenguinMail-symbolic",
            "io.github.c9dev.PenguinMail-unread-symbolic",
        ] {
            let svg = std::fs::read_to_string(apps.join(format!("{name}.svg"))).unwrap();
            assert!(
                svg.contains(
                    r#"<style id="current-color-scheme" type="text/css">.ColorScheme-Text{"#
                ),
                "{name} names KDE's color scheme"
            );
            let shapes = ["<path", "<rect", "<circle"]
                .iter()
                .map(|tag| svg.matches(tag).count())
                .sum::<usize>();
            assert!(shapes > 0, "{name}");
            assert_eq!(
                svg.matches(r#"class="ColorScheme-Text" fill="currentColor""#)
                    .count(),
                shapes,
                "every shape in {name} follows the panel's text color"
            );
        }
    }

    /// An install's icons sit in share/icons beside the bin folder that
    /// holds the program. A snap's are not on the host's search path, so
    /// the tray names the folder; a build run from target/ has none.
    #[test]
    fn the_icon_folder_is_found_beside_the_program() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("bin/penguin-mail");
        assert_eq!(super::icons_beside(&exe), None);
        let glyph = root
            .path()
            .join("share/icons/hicolor/symbolic/apps")
            .join(format!("{}-unread-symbolic.svg", crate::APP_ID));
        std::fs::create_dir_all(glyph.parent().unwrap()).unwrap();
        std::fs::write(&glyph, "<svg/>").unwrap();
        assert_eq!(
            super::icons_beside(&exe),
            Some(root.path().join("share/icons"))
        );
    }

    /// The Flatpak's /app/share/icons is invisible to the host's shell, so
    /// the tray names no folder there, though the glyph sits in it.
    #[test]
    fn a_flatpak_names_no_icon_folder_but_a_snap_does() {
        use mailrs_client::packaging::Packaging;
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("bin/penguin-mail");
        let glyph = root
            .path()
            .join("share/icons/hicolor/symbolic/apps")
            .join(format!("{}-unread-symbolic.svg", crate::APP_ID));
        std::fs::create_dir_all(glyph.parent().unwrap()).unwrap();
        std::fs::write(&glyph, "<svg/>").unwrap();
        assert_eq!(super::icon_theme_path(Packaging::Flatpak, &exe), "");
        assert_eq!(
            super::icon_theme_path(Packaging::Snap, &exe),
            root.path().join("share/icons").to_string_lossy()
        );
    }

    #[test]
    fn the_tray_counts_unread_mail_in_a_sentence() {
        assert_eq!(summary(0), "No unread mail");
        assert_eq!(summary(1), "1 unread message");
        assert_eq!(summary(7), "7 unread messages");
    }

    #[test]
    fn an_account_line_says_what_its_number_counts() {
        assert_eq!(account_line("ann@example.com", 0), "ann@example.com");
        assert_eq!(
            account_line("ann@example.com", 1),
            "ann@example.com, 1 unread message"
        );
        assert_eq!(
            account_line("ann@example.com", 3),
            "ann@example.com, 3 unread messages"
        );
    }

    fn unread(id: AccountId, email: &str, unread: i64) -> AccountUnread {
        AccountUnread {
            id,
            email: email.into(),
            unread,
        }
    }

    #[test]
    fn the_menu_lists_only_accounts_with_unread_mail_in_their_order() {
        let lines = account_lines(&[
            unread(1, "a@example.com", 0),
            unread(2, "b@example.com", 4),
            unread(3, "c@example.com", 0),
            unread(4, "d@example.com", 1),
        ]);
        assert_eq!(
            lines,
            [
                AccountLine::Unread {
                    id: 2,
                    label: "b@example.com, 4 unread messages".into()
                },
                AccountLine::Unread {
                    id: 4,
                    label: "d@example.com, 1 unread message".into()
                },
            ]
        );
    }

    #[test]
    fn the_menu_says_so_when_nothing_is_unread() {
        let lines = account_lines(&[unread(1, "a@example.com", 0), unread(2, "b@example.com", 0)]);
        assert_eq!(lines, [AccountLine::NoUnread("No unread mail".into())]);
    }

    #[test]
    fn the_menu_lists_nothing_without_accounts() {
        assert_eq!(account_lines(&[]), []);
    }

    #[test]
    fn a_holiday_sends_its_own_pixmap_and_no_name() {
        use ksni::Tray;
        let mut tray = tray(3);
        assert_eq!(tray.icon_name(), format!("{}-unread", crate::APP_ID));
        tray.season = vec![ksni::Icon {
            width: 1,
            height: 1,
            data: vec![255, 1, 2, 3],
        }];
        assert_eq!(tray.icon_name(), "");
        assert_eq!(tray.icon_pixmap().len(), 1);
        tray.unread = 0;
        assert_eq!(tray.icon_pixmap().len(), 1, "read or unread, the hat stays");
    }

    #[test]
    fn choosing_an_account_line_asks_to_open_that_inbox() {
        use ksni::Tray;
        use ksni::menu::MenuItem;
        let (commands, received) = async_channel::unbounded();
        let mut tray = super::MailTray {
            unread: 4,
            show_count: true,
            accounts: vec![unread(1, "a@example.com", 0), unread(2, "b@example.com", 4)],
            commands,
            can_update: false,
            update: None,
            icon_theme_path: String::new(),
            season: Vec::new(),
        };
        let menu = tray.menu();
        let MenuItem::Standard(line) = &menu[0] else {
            panic!("the first item is an account line");
        };
        assert_eq!(line.label, "b@example.com, 4 unread messages");
        (line.activate)(&mut tray);
        assert!(matches!(
            received.try_recv(),
            Ok(super::TrayCommand::OpenInbox(2))
        ));
        assert!(matches!(menu[1], MenuItem::Separator));
    }

    #[test]
    fn mark_all_read_becomes_disabled_when_the_unread_count_reaches_zero() {
        use ksni::Tray;
        use ksni::menu::MenuItem;

        let mut tray = tray(0);
        for count in [0, 1, 4, 0] {
            tray.unread = count;
            let menu = tray.menu();
            let item = menu
                .iter()
                .find_map(|item| match item {
                    MenuItem::Standard(item) if item.label == "Mark All as Read" => Some(item),
                    _ => None,
                })
                .expect("the action stays visible even with no unread mail");
            assert_eq!(item.enabled, count > 0, "unread count: {count}");
        }
    }

    #[test]
    fn choosing_mark_all_read_sends_one_read_all_command() {
        use ksni::Tray;
        use ksni::menu::MenuItem;

        let (commands, received) = async_channel::unbounded();
        let mut tray = tray(4);
        tray.commands = commands;
        tray.accounts = vec![unread(1, "a@example.com", 1), unread(2, "b@example.com", 3)];
        let menu = tray.menu();
        let item = menu
            .iter()
            .find_map(|item| match item {
                MenuItem::Standard(item) if item.label == "Mark All as Read" => Some(item),
                _ => None,
            })
            .expect("the menu offers to mark all inboxes read");
        assert!(item.enabled);
        (item.activate)(&mut tray);
        assert!(matches!(
            received.try_recv(),
            Ok(super::TrayCommand::ReadAll)
        ));
        assert!(received.try_recv().is_err(), "one click sends one command");
    }
}
