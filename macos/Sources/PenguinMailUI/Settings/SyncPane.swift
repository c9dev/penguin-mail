import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Sync: how often mail is checked, how far back it reaches and what is
/// kept. A choice applies at once.
struct SyncPane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            PaneForm(
                groups: model.sync,
                setSwitch: { _, _ in },
                choose: { key, index in Task { await model.setSync(key, index) } })
            ForEach(Array(model.startup.enumerated()), id: \.offset) { _, group in
                StartupSection(
                    group: group, login: model.login,
                    setSwitch: { key, on in Task { await model.set(key, on: on, in: .sync) } })
            }
        }
        .formStyle(.grouped)
        .task { await model.load(.sync) }
    }
}
