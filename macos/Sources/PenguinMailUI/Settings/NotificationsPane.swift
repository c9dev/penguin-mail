import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Notifications: the main switch, what a notification shows, and the
/// buttons it offers. Rust turns off the rows the main switch makes moot.
struct NotificationsPane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            PaneForm(
                groups: model.notifications,
                setSwitch: { key, on in Task { await model.set(key, on: on, in: .notifications) } },
                choose: { key, index in Task { await model.choose(key, index, in: .notifications) } })
        }
        .formStyle(.grouped)
        .task { await model.load(.notifications) }
    }
}
