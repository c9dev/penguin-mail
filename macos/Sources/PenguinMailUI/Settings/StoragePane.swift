import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Storage: how much mail this computer keeps. A shorter time asks first,
/// since older mail leaves this computer.
struct StoragePane: View {
    @Bindable var model: SettingsModel

    var body: some View {
        Form {
            PaneForm(
                groups: model.storage,
                setSwitch: { _, _ in },
                choose: { key, index in Task { await model.setStorage(key, index) } })
        }
        .formStyle(.grouped)
        .task { await model.load(.storage) }
        .alert(
            model.shorter?.question.title ?? "",
            isPresented: Binding(
                get: { model.shorter != nil },
                set: { if !$0 { model.shorter = nil } }),
            presenting: model.shorter
        ) { asked in
            Button(asked.question.confirm, role: .destructive) {
                Task { await model.keepLess(asked) }
            }
            Button(asked.question.cancel, role: .cancel) {}
        } message: { asked in
            Text(asked.question.body)
        }
    }
}
