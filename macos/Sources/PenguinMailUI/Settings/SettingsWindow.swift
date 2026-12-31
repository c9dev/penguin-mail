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
            ZStack {
            TabView(selection: $model.selected) {
                firstPanes
                lastPanes
            }
            .opacity(model.query.isEmpty ? 1 : 0)
            if !model.query.isEmpty {
                SearchResults(model: model)
            }
            }
            .sheet(item: Bindable(model.sheets).naming) { sheet in
                AccountNamingSheet(sheets: model.sheets, sheet: sheet)
            }
            .sheet(item: Bindable(model.sheets).removing) { sheet in
                AccountRemovalSheet(sheets: model.sheets, sheet: sheet)
            }
            .searchable(text: $model.query, prompt: Text(tr("Search")))
            .onChange(of: model.query) { Task { await model.search() } }
            // Wide enough for all twelve panes and the search field in the
            // toolbar; narrower, macOS folds the last panes into a menu.
            .frame(width: Self.width, height: 560)
        }

        // Two halves: one builder takes ten tabs at most.
        @TabContentBuilder<SettingsModel.Pane>
        private var firstPanes: some TabContent<SettingsModel.Pane> {
            Tab(tr("Accounts"), systemImage: "at", value: SettingsModel.Pane.accounts) {
                AccountsSettings(model: model)
            }
            Tab(tr("Reading"), systemImage: "envelope.open", value: SettingsModel.Pane.reading) {
                ReadingPane(model: model)
            }
            Tab(tr("Privacy"), systemImage: "hand.raised", value: SettingsModel.Pane.privacy) {
                PrivacyPane(model: model)
            }
            Tab(tr("Writing"), systemImage: "square.and.pencil", value: SettingsModel.Pane.writing) {
                WritingPane(model: model)
            }
            Tab(tr("AI"), systemImage: "sparkles", value: SettingsModel.Pane.ai) {
                AIPane(model: model)
            }
            Tab(tr("Notifications"), systemImage: "bell", value: SettingsModel.Pane.notifications) {
                NotificationsPane(model: model)
            }
        }

        @TabContentBuilder<SettingsModel.Pane>
        private var lastPanes: some TabContent<SettingsModel.Pane> {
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
            Tab(tr("Storage"), systemImage: "internaldrive", value: SettingsModel.Pane.storage) {
                StoragePane(model: model)
            }
        }

        private static let width: CGFloat = 1120
    }
}

/// What a search found: each hit with its pane, to open it.
private struct SearchResults: View {
    @Bindable var model: SettingsModel

    var body: some View {
        List {
            if model.hits.isEmpty {
                Text(tr("No Results")).foregroundStyle(.secondary)
            }
            ForEach(Array(model.hits.enumerated()), id: \.offset) { _, hit in
                Button { model.open(hit: hit) } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(hit.title)
                        if let line = hit.line {
                            Text(line).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                        }
                        Text(hit.pane.title).font(.caption).foregroundStyle(.tertiary)
                    }
                }
                .buttonStyle(.plain)
            }
        }
        .background(.background)
    }
}

extension PaneKind {
    /// The pane's name in the toolbar.
    var title: String {
        switch self {
        case .accounts: tr("Accounts")
        case .reading: tr("Reading")
        case .writing: tr("Writing")
        case .notifications: tr("Notifications")
        case .calendar: tr("Calendar")
        case .appearance: tr("Appearance")
        case .keyboard: tr("Keyboard")
        case .sync: tr("Sync")
        case .rules: tr("Rules")
        case .ai: tr("AI")
        case .storage: tr("Storage")
        case .privacy: tr("Privacy")
        }
    }
}
