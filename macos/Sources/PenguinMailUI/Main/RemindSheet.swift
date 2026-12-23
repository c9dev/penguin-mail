import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Remind Me: the times Rust offers, then a date and time of the person's
/// own. Choosing one sets the conversations aside until then.
struct RemindSheet: View {
    let model: MainModel
    let ask: MainModel.RemindAsk
    @Environment(\.dismiss) private var dismiss
    @State private var custom = Date().addingTimeInterval(60 * 60 * 24)
    @State private var choosingCustom = false
    @State private var working = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Remind Me")).font(.headline)
            ForEach(model.remindPresets(), id: \.at) { preset in
                Button(preset.title) { remind(Date(timeIntervalSince1970: Double(preset.at) / 1000)) }
                    .disabled(working)
            }
            Divider()
            if choosingCustom {
                DatePicker(tr("Custom…"), selection: $custom, in: Date()...)
                    .datePickerStyle(.graphical)
                Button(tr("Remind Me")) { remind(custom) }
                    .keyboardShortcut(.defaultAction).seasonFilled()
                    .disabled(working)
            } else {
                Button(tr("Custom…")) { choosingCustom = true }
            }
            HStack {
                Spacer()
                Button(tr("Cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(working)
            }
        }
        .padding(20)
        .frame(width: 320)
    }

    private func remind(_ date: Date) {
        working = true
        Task {
            await model.remind(at: date, on: ask.key)
            dismiss()
        }
    }
}
