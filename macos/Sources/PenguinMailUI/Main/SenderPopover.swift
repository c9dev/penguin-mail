import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What a click on a sender's face or name opens: the contact card. Rust
/// reads the address book, or the message header for a stranger, and words
/// the buttons; this draws it and passes each choice on.
struct SenderPopover: View {
    let card: SenderCard
    var palette: [String] = []
    /// Leaves the sender's mailing list; nil when the message is from none.
    var unsubscribe: (() -> Void)?
    let block: () -> Void

    var body: some View {
        let contact = card.data.contact
        VStack(spacing: 10) {
            ContactAvatar(face: contact.face, palette: palette, size: 72)
            Text(contact.name)
                .font(.title3.weight(.semibold))
                .multilineTextAlignment(.center)
                .textSelection(.enabled)
            if let organization = contact.organization {
                Text(organization).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            VStack(alignment: .leading, spacing: 0) {
                ForEach(contact.addresses, id: \.address) { line in
                    Button { card.writeTo(line.address) } label: {
                        CardLine(symbol: "envelope", title: line.address, sub: line.sub)
                    }
                    .accessibilityLabel("\(line.sub), \(line.address)")
                }
                if let phone = contact.phone {
                    CardLine(symbol: "phone", title: phone, sub: tr("Phone"))
                }
            }
            .buttonStyle(.plain)
            HStack(spacing: 6) {
                CardButton(symbol: "square.and.pencil", title: card.data.newMessageTitle) {
                    card.writeTo(contact.email)
                }
                CardButton(symbol: card.data.isVip ? "star.fill" : "star", title: card.data.vipTitle) {
                    Task { await card.toggleVip() }
                }
                if card.searchMail != nil {
                    CardButton(symbol: "magnifyingglass", title: tr("All Their Mail")) { card.allMail() }
                }
                if card.canShowInContacts {
                    CardButton(symbol: "person.crop.circle", title: tr("Show in Contacts")) {
                        card.showInContacts()
                    }
                }
            }
            Divider()
            VStack(alignment: .leading, spacing: 6) {
                Button(card.data.copyTitle) {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(card.data.address, forType: .string)
                }
                if let unsubscribe { Button(tr("Unsubscribe…"), action: unsubscribe) }
                Button(tr("Block Sender…"), action: block)
            }
            .buttonStyle(.plain)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(16)
        .frame(width: 320)
    }
}

/// One line of the card: an icon, the value and what it is.
private struct CardLine: View {
    let symbol: String
    let title: String
    let sub: String

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: symbol).foregroundStyle(.secondary).frame(width: 18)
            VStack(alignment: .leading, spacing: 1) {
                Text(title).lineLimit(1).truncationMode(.middle)
                Text(sub).font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 5)
        .contentShape(Rectangle())
        .help(title)
    }
}

/// A small button with its icon over its words.
private struct CardButton: View {
    let symbol: String
    let title: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(spacing: 3) {
                Image(systemName: symbol)
                Text(title).font(.caption).lineLimit(2).multilineTextAlignment(.center)
            }
            .frame(maxWidth: .infinity, minHeight: 44)
        }
        .buttonStyle(.bordered)
        .controlSize(.small)
    }
}
