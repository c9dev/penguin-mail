import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Startup: whether macOS starts the app at login, then Rust's rows about
/// the app with no window open.
struct StartupSection: View {
    let group: PaneGroup
    let login: LoginItemModel?
    let setSwitch: (String, Bool) -> Void

    var body: some View {
        Section {
            if let login { LoginRow(login: login) }
            ForEach(Array(group.rows.enumerated()), id: \.offset) { _, row in
                RowView(row: row, setSwitch: setSwitch, choose: { _, _ in })
            }
        } header: {
            if let title = group.title { Text(title) }
        }
    }
}

/// The switch shows what macOS says, not what was last asked for.
private struct LoginRow: View {
    let login: LoginItemModel

    var body: some View {
        LabeledRow(title: tr("Start at Login"), line: line) {
            HStack {
                if login.state == .needsApproval {
                    Button(tr("Open System Settings")) { login.openSystemSettings() }
                }
                Toggle(
                    tr("Start at Login"),
                    isOn: Binding(
                        get: { login.state == .on || login.state == .needsApproval }, set: { login.set($0) })
                )
                .labelsHidden()
                .toggleStyle(.switch)
            }
        }
        .disabled(login.state == .unavailable)
        .onAppear { login.refresh() }
        // The person may come back from System Settings with another answer.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            login.refresh()
        }
    }

    private var line: String {
        if let failure = login.failure { return failure }
        switch login.state {
        case .unavailable: return tr("Not available in demo mode")
        case .needsApproval: return tr("macOS waits for you to allow Penguin Mail under Login Items in System Settings")
        case .on, .off: return tr("Penguin Mail keeps syncing with no window open")
        }
    }
}
