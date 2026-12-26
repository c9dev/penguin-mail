import PenguinMailModel
import SwiftUI

/// The Cancel button of a sheet that holds typing. Pressed, or Escape in
/// its place, it asks "Discard Changes?" while `changed` says there is
/// something to lose, and closes the sheet otherwise.
struct DiscardingCancel: View {
    let changed: Bool
    let close: () -> Void
    @State private var asking = false

    var body: some View {
        Button(tr("Cancel")) {
            if changed { asking = true } else { close() }
        }
        .keyboardShortcut(.cancelAction)
        .interactiveDismissDisabled(changed)
        .alert(tr("Discard Changes?"), isPresented: $asking) {
            Button(tr("Keep Editing"), role: .cancel) {}
            Button(tr("Discard"), role: .destructive, action: close)
        } message: {
            Text(tr("What you wrote has not been saved."))
        }
    }
}
