import PenguinMailModel
import SwiftUI

/// The line over All Inboxes while sent mail waits on a reply, with Review,
/// which shows Follow Up, and a close button that hides it until the next
/// launch. Rust words it; as in the GTK app.
struct FollowUpBannerView: View {
    let line: String
    let review: () -> Void
    let hide: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "arrowshape.turn.up.left")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(line)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(tr("Review"), action: review)
            Button(action: hide) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .help(tr("Hide Until Next Launch"))
                .accessibilityLabel(tr("Hide Until Next Launch"))
        }
        .padding(8)
        .background(.bar)
        .accessibilityElement(children: .contain)
    }
}
