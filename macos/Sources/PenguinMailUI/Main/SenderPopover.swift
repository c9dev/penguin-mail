import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What a click on a sender's face or name opens: who they are, and the
/// few things to do with the address. The full contact card comes later.
struct SenderPopover: View {
    let card: SenderCard
    let newMessage: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !card.data.name.isEmpty {
                Text(card.data.name).font(.headline)
            }
            Text(card.data.address).textSelection(.enabled).foregroundStyle(.secondary)
            Divider()
            Button(card.data.vipTitle) { Task { await card.toggleVip() } }
            Button(card.data.copyTitle) {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(card.data.address, forType: .string)
            }
            Button(card.data.newMessageTitle) { newMessage(card.data.address) }
        }
        .buttonStyle(.plain)
        .padding(12)
        .frame(minWidth: 220, alignment: .leading)
    }
}
