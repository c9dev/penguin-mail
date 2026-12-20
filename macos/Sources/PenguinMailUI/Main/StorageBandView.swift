import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One account's warning above the list: its server is nearly full, or
/// full. Rust words it; Review Storage opens Settings on the account.
struct StorageBandView: View {
    let band: StorageBandData
    let review: () -> Void
    let hide: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "externaldrive.badge.exclamationmark")
                .foregroundStyle(band.full ? Color.red : Color.orange)
                .accessibilityHidden(true)
            Text(band.line)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.disabled)
            Spacer(minLength: 8)
            Button(tr("Review Storage"), action: review)
            Button(action: hide) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .help(tr("Hide Storage Warning Until Next Launch"))
                .accessibilityLabel(tr("Hide Storage Warning Until Next Launch"))
        }
        .padding(8)
        .background(.bar)
        .accessibilityElement(children: .contain)
    }
}
