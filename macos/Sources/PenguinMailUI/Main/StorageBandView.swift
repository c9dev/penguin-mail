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
            // The words and Review Storage share a line where the list is
            // wide enough, and Review Storage moves under the words where it
            // is not, so the address never breaks mid-word; as in GTK.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    words.fixedSize()
                    Spacer(minLength: 0)
                    Button(tr("Review Storage"), action: review)
                }
                // Five lines at most, for the reason the follow-up banner
                // has three: the narrowest list must not set the window's
                // least height.
                VStack(alignment: .leading, spacing: 6) {
                    words.lineLimit(1...5).help(band.line)
                    Button(tr("Review Storage"), action: review)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: hide) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .help(tr("Hide Storage Warning Until Next Launch"))
                .accessibilityLabel(tr("Hide Storage Warning Until Next Launch"))
        }
        .padding(8)
        .background(.bar)
        .accessibilityElement(children: .contain)
    }

    /// The band's words with a break allowed before the address's "@", for
    /// a list too narrow for the whole address. Only for show: the text is
    /// not selectable, so the hidden character never reaches a clipboard.
    private var words: some View {
        Text(band.line.replacingOccurrences(of: "@", with: "\u{200B}@", options: [], range: band.line.range(of: "@")))
            .textSelection(.disabled)
    }
}
