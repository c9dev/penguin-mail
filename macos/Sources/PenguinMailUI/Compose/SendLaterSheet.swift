import PenguinMailModel
import SwiftUI

/// Asks for the date and time a message goes out, as Mail's Send Later
/// does when its presets are not the time wanted.
struct SendLaterSheet: View {
    @Bindable var model: ComposeModel
    @State private var when = Date().addingTimeInterval(3600)

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Send Later")).font(.headline)
            Text(tr("Penguin Mail sends it at this time while it is running."))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            DatePicker(
                tr("Send Later"), selection: $when,
                in: Date().addingTimeInterval(60)...,
                displayedComponents: .date
            )
            .datePickerStyle(.graphical)
            .labelsHidden()
            DatePicker(
                tr("Send Later"), selection: $when,
                displayedComponents: .hourAndMinute
            )
            .datePickerStyle(.field)
            .labelsHidden()
            HStack {
                Spacer()
                Button(tr("Cancel")) { model.choosingTime = false }
                    .keyboardShortcut(.cancelAction)
                Button(tr("Schedule")) { Task { await model.schedule(at: when) } }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 340)
    }
}
