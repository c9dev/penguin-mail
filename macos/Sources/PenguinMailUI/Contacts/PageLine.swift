import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One line of a person's page: Rust's icon, its words and the sentence
/// under them. A line with a link is a button, so the keyboard and
/// VoiceOver reach it too.
struct PageLine: View {
    @Environment(\.accentText) private var accentText
    let line: ContactLineData
    let model: ContactsModel
    let writeFrom: Int64
    var showsPhoneButtons = false

    var body: some View {
        if let link = line.link {
            Button { model.follow(link, writeFrom: writeFrom) } label: { content(linked: true) }
                .buttonStyle(.plain)
                .accessibilityLabel(spoken)
                .accessibilityAddTraits(.isLink)
        } else {
            HStack(spacing: 10) {
                content(linked: false)
                    .help(line.tip ?? "")
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel(spoken)
                if showsPhoneButtons {
                    phoneButtons(model.phoneActions(for: line))
                }
            }
        }
    }

    @ViewBuilder
    private func phoneButtons(_ actions: [ContactsModel.PhoneAction]) -> some View {
        let messages = actions.filter { $0.menuItem != nil }
        if messages.count > 1 {
            let label = fill(tr("Message {number}"), ["number": line.text])
            Menu {
                ForEach(messages) { action in
                    Button(action.menuItem ?? action.label) {
                        model.openPhone(action.url, action.failure)
                    }
                }
            } label: {
                phoneIcon("message")
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .help(label)
            .accessibilityLabel(label)
        } else if let message = messages.first {
            direct(message, icon: "message")
        }
        if let call = actions.first(where: { $0.menuItem == nil }) {
            direct(call, icon: "phone")
        }
    }

    private func direct(_ action: ContactsModel.PhoneAction, icon: String) -> some View {
        Button {
            model.openPhone(action.url, action.failure)
        } label: {
            phoneIcon(icon)
        }
        .buttonStyle(.borderless)
        .help(action.label)
        .accessibilityLabel(action.label)
    }

    private func phoneIcon(_ symbol: String) -> some View {
        Image(systemName: symbol)
            .frame(width: 24, height: 24)
            .contentShape(Rectangle())
    }

    private var spoken: String { line.sub.isEmpty ? line.text : "\(line.text), \(line.sub)" }

    private func content(linked: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: Self.symbol(line.icon))
                .frame(width: 18).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 1) {
                Text(line.text).foregroundStyle(linked ? accentText : .primary)
                    .textSelection(.enabled)
                if !line.sub.isEmpty {
                    Text(line.sub).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
    }

    /// The SF Symbol for Rust's icon names.
    static func symbol(_ icon: ContactIconKind) -> String {
        switch icon {
        case .building: "building.2"
        case .mail: "envelope"
        case .phone: "phone"
        case .globe: "globe"
        case .pin: "mappin.and.ellipse"
        case .cake: "birthday.cake"
        case .star: "star"
        case .note: "note.text"
        case .tag: "tag"
        case .chat: "bubble.left"
        case .key: "key"
        case .image: "photo"
        }
    }
}
