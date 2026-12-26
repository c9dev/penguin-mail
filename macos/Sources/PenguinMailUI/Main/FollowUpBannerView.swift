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
            // The line and Review share a row where the list is wide
            // enough, and Review moves under the line where it is not, as
            // the storage band does.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    Text(line).fixedSize()
                    Spacer(minLength: 0)
                    Button(tr("Review"), action: review)
                }
                // Three lines at most: a wrap without a bound let the
                // narrowest list ask for a line a word, which made the
                // window's least height taller than the screen.
                VStack(alignment: .leading, spacing: 6) {
                    Text(line).lineLimit(1...3)
                    Button(tr("Review"), action: review)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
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
