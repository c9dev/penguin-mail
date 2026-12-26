import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The providers to choose from, and the ways to add an account by hand.
/// The first-run window and the sheet draw the same page.
public struct PickView: View {
    let page: PickPage
    let tile: (TileKind) -> Void
    let byHand: (ByHandKind) -> Void

    public init(
        page: PickPage, tile: @escaping (TileKind) -> Void, byHand: @escaping (ByHandKind) -> Void
    ) {
        self.page = page
        self.tile = tile
        self.byHand = byHand
    }

    /// Scrolls where it does not fit: in the first-run window made small, or
    /// in a language with longer words.
    public var body: some View {
        ScrollView { choices }
            .scrollBounceBehavior(.basedOnSize)
            .defaultScrollAnchor(.center, for: .alignment)
    }

    /// The whole page, at the height it needs.
    var choices: some View {
        VStack(spacing: 18) {
            VStack(spacing: 6) {
                Text(page.title).font(.title2.weight(.semibold))
                Text(page.lede)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            LazyVGrid(
                columns: [GridItem(.adaptive(minimum: 150, maximum: 200), spacing: 12)], spacing: 12
            ) {
                ForEach(page.tiles, id: \.kind) { item in
                    Button { tile(item.kind) } label: { TileLabel(tile: item) }
                        .buttonStyle(.plain)
                        // The tile says what it is, and that it signs in
                        // through a browser, to a screen reader.
                        .accessibilityLabel(item.described)
                }
            }
            Label {
                Text(page.legend).font(.caption).foregroundStyle(.secondary)
            } icon: {
                Image(systemName: "globe").foregroundStyle(.secondary)
            }
            .accessibilityHidden(true)
            Divider()
            VStack(spacing: 0) {
                ForEach(page.byHand, id: \.kind) { row in
                    Button { byHand(row.kind) } label: {
                        HStack {
                            VStack(alignment: .leading) {
                                Text(row.title)
                                Text(row.subtitle).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Image(systemName: "chevron.right").foregroundStyle(.tertiary)
                        }
                        .padding(.vertical, 6)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .padding(24)
    }
}

private struct TileLabel: View {
    let tile: TileData

    var body: some View {
        VStack(spacing: 8) {
            ZStack(alignment: .topTrailing) {
                StampView(stamp: tile.stamp, size: 48)
                if tile.inBrowser {
                    Image(systemName: "globe")
                        .font(.caption2)
                        .padding(3)
                        .background(.regularMaterial, in: Circle())
                        .offset(x: 8, y: -6)
                }
            }
            Text(tile.title).font(.headline)
            Text(tile.subtitle)
                .font(.caption)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .lineLimit(2, reservesSpace: true)
        }
        .frame(maxWidth: .infinity)
        .padding(12)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
        .contentShape(Rectangle())
    }
}
