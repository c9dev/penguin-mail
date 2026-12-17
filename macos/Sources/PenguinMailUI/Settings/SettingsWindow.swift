import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The Settings window: a toolbar of panes, as Mail has. The later panes
/// join the list as they arrive. Rust builds every row; the window opens
/// its side of the core as it appears and closes it as it goes, so an
/// answer that comes late reaches nothing.
public struct SettingsWindow: View {
    let model: SettingsModel?

    public init(model: SettingsModel?) {
        self.model = model
    }

    public var body: some View {
        if let model {
            Pane(model: model)
        } else {
            ProgressView().frame(width: 520, height: 300)
        }
    }

    private struct Pane: View {
        @Bindable var model: SettingsModel

        var body: some View {
            TabView(selection: $model.selected) {
                Tab(tr("Accounts"), systemImage: "at", value: SettingsModel.Pane.accounts) {
                    AccountsSettings(model: model)
                }
                Tab(tr("Reading"), systemImage: "envelope.open", value: SettingsModel.Pane.reading) {
                    ReadingPane(model: model)
                }
                Tab(tr("Writing"), systemImage: "square.and.pencil", value: SettingsModel.Pane.writing) {
                    WritingPane(model: model)
                }
                Tab(tr("Notifications"), systemImage: "bell", value: SettingsModel.Pane.notifications) {
                    NotificationsPane(model: model)
                }
                Tab(tr("Calendar"), systemImage: "calendar", value: SettingsModel.Pane.calendar) {
                    CalendarPane(model: model)
                }
                Tab(tr("Appearance"), systemImage: "paintbrush", value: SettingsModel.Pane.appearance) {
                    AppearancePane(model: model)
                }
                Tab(tr("Keyboard"), systemImage: "keyboard", value: SettingsModel.Pane.keyboard) {
                    KeyboardSettings(model: model)
                }
                Tab(tr("Rules"), systemImage: "line.3.horizontal.decrease.circle", value: SettingsModel.Pane.rules) {
                    RulesSettings(model: model)
                }
                Tab(tr("Sync"), systemImage: "arrow.triangle.2.circlepath", value: SettingsModel.Pane.sync) {
                    SyncPane(model: model)
                }
            }
            .frame(width: 600, height: 560)
        }
    }
}
