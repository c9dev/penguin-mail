import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Reading: the inbox and bookings as Rust lists them, then the message
/// actions.
struct ReadingPane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            PaneForm(
                groups: model.reading,
                setSwitch: { key, on in Task { await model.set(key, on: on, in: .reading) } },
                choose: { key, index in Task { await model.choose(key, index, in: .reading) } })
            MessageActionsGroup(model: model.actions)
        }
        .formStyle(.grouped)
        .task { await model.load(.reading) }
    }
}
