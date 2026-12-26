import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Over a message the server still holds for its hour: why it cannot be
/// changed here, in Rust's words, and Cancel Send when the server lets it
/// be canceled.
struct LockedBanner: View {
    let model: ComposeModel
    let locked: LockedData

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Image(systemName: "lock.fill").foregroundStyle(.secondary)
            Text(locked.notice)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            if locked.cancel != nil {
                Button(tr("Cancel Send")) { Task { await model.cancelLockedSend() } }
            }
        }
        .padding(10)
        .background(.bar)
        .accessibilityElement(children: .combine)
    }
}
