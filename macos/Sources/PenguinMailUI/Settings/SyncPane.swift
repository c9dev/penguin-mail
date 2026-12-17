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
        }
        .formStyle(.grouped)
        .task { await model.load(.sync) }
    }
}
