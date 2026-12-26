import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The seven colors a flag takes, as Mail draws them.
enum FlagTint {
    static func color(_ kind: FlagColorKind) -> Color {
        switch kind {
        case .red: .red
        case .orange: .orange
        case .yellow: .yellow
        case .green: .green
        case .blue: .blue
        case .purple: .purple
        case .gray: .gray
        }
    }
}

/// One row, as Mail draws it: the unread dot in a leading column, a face
/// when the list has any, the sender with the date trailing, the subject,
/// and lines of summary. Rust words every line and decides which marks
/// show; this draws them. Text is shown as the core sent it, in whatever
/// script, with the writing direction left to the text itself.
struct ThreadRowView: View {
    @Environment(\.accent) private var accent
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let row: ThreadRow
    let look: ListLookData?
    let faces: Faces
    let showsFace: Bool
    /// The conversation has a task still open.
    var hasTask = false
    /// The pointer is over the row: its buttons stand in the date's place.
    var pointed = false
    /// Presses one of them.
    var press: (RowButtonKind) -> Void = { _ in }

    /// The row shows its buttons now. Rust says which it offers; a message
    /// waiting to go offers none and keeps its date.
    private var showsButtons: Bool { pointed && (row.buttons.trash || row.buttons.flag) }

    private var compact: Bool { look?.density == .compact }
    private var palette: [String] { look?.palette ?? [] }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            Circle()
                .fill(row.unread ? accent : .clear)
                .frame(width: 9, height: 9)
                .frame(width: 14)
                .accessibilityHidden(true)
            if showsFace, !compact, let avatar = row.avatar {
                FaceView(avatar: avatar, faces: faces, palette: palette)
                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 4 }
            }
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    if let dot = row.accountDot, Int(dot) < palette.count {
                        // The account's color, as the dot beside its name in
                        // the sidebar. It is a short bar, as in the GTK app,
                        // so it never reads as a second unread dot; the
                        // pointer names the account.
                        RoundedRectangle(cornerRadius: 1.5)
                            .fill(Color(hex: palette[Int(dot)]))
                            .frame(width: 3, height: 12)
                            .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 2 }
                            .help(row.accountName ?? "")
                            .accessibilityHidden(true)
                    }
                    if row.vip {
                        Image(systemName: "star.fill")
                            .font(.caption)
                            .foregroundStyle(.yellow)
                            .accessibilityLabel(tr("VIP"))
                    }
                    Text(row.from)
                        .font(.headline)
                        .fontWeight(emphasizeSender ? .bold : .regular)
                        .lineLimit(1)
                    if row.count > 1 {
                        Text(row.count, format: .number)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                    if compact { Text(row.subject).font(.subheadline).lineLimit(1) }
                    Spacer(minLength: 6)
                    marks
                    if row.held {
                        // A Send Later message the server holds and sends:
                        // the chip stands where the date would.
                        Label(tr("On the server"), systemImage: "icloud")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1)
                            .background(.quaternary, in: Capsule())
                            .lineLimit(1)
                    } else if !row.scheduled {
                        // The buttons fade in over the date, which keeps its
                        // room so the line does not move.
                        Text(row.dateWords)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .opacity(showsButtons ? 0 : 1)
                            .overlay(alignment: .trailing) {
                                if showsButtons { rowButtons.transition(.opacity) }
                            }
                            .animation(reduceMotion ? nil : .easeInOut(duration: 0.16), value: showsButtons)
                    }
                }
                if !compact {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(row.subject)
                            .font(.subheadline)
                            .fontWeight(emphasizeSubject ? .semibold : .regular)
                            .lineLimit(1)
                        Spacer(minLength: 6)
                        if let flag = row.flag {
                            Image(systemName: "flag.fill")
                                .font(.caption)
                                .foregroundStyle(FlagTint.color(flag))
                                .accessibilityLabel(tr("Flag"))
                        }
                    }
                    if let booking = row.booking, !row.held {
                        Text(booking.fact).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
                    }
                    if row.snippetLines > 0 {
                        Text(row.snippet)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .lineLimit(Int(row.snippetLines), reservesSpace: true)
                        if let note = row.note {
                            Text(note).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        }
                    }
                }
            }
            .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
        }
        .padding(.vertical, compact ? 2 : 5)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(hasTask ? "\(row.spoken), \(tr("Has a task"))" : row.spoken)
    }

    /// Move to Trash and Flag, for the mouse. Neither takes the focus, so
    /// the list stays one stop for the keyboard; Delete, the Message menu
    /// and the row's menu do the same from the keyboard and VoiceOver.
    private var rowButtons: some View {
        HStack(spacing: 2) {
            if row.buttons.trash {
                rowButton("trash", tr("Move to Trash")) { press(.trash) }
            }
            if row.buttons.flag {
                rowButton(row.flagged ? "flag.slash" : "flag", row.flagged ? tr("Unflag") : tr("Flag")) {
                    press(.flag)
                }
            }
        }
        .fixedSize()
    }

    private func rowButton(_ symbol: String, _ name: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.subheadline)
                .frame(width: 22, height: 18)
                .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .focusable(false)
        .foregroundStyle(.secondary)
        .help(name)
        .accessibilityLabel(name)
    }

    private var emphasizeSender: Bool {
        (row.unread && look?.boldUnread != false) || look?.boldSenders == true
    }

    private var emphasizeSubject: Bool { row.unread && look?.boldUnread != false }

    /// The small marks after the sender: a task, muted, attached,
    /// invited, booked and protected.
    @ViewBuilder private var marks: some View {
        if hasTask {
            Image(systemName: "checkmark.circle").font(.caption).foregroundStyle(.secondary)
                // SwiftUI takes a tick for "selected", and the row would say so.
                .accessibilityRemoveTraits(.isSelected)
                .help(tr("Has a task"))
                .accessibilityLabel(tr("Has a task"))
        }
        if row.muted {
            Image(systemName: "bell.slash").font(.caption).foregroundStyle(.secondary)
                .accessibilityLabel(tr("Mute"))
        }
        if row.attachments {
            Image(systemName: "paperclip").font(.caption).foregroundStyle(.secondary)
                .accessibilityLabel(tr("Attachments"))
        }
        if row.invitation {
            Image(systemName: "calendar").font(.caption).foregroundStyle(.secondary)
                .accessibilityLabel(tr("Invitation"))
        }
        if let booking = row.booking {
            Image(systemName: Self.symbol(forBooking: booking.icon))
                .font(.caption).foregroundStyle(.secondary)
                .help(booking.kind)
                .accessibilityLabel(booking.kind)
        }
        if let word = row.protection {
            Image(systemName: word == tr("Signed") ? "checkmark.seal" : "lock")
                .font(.caption).foregroundStyle(.secondary)
                .help(word)
                .accessibilityLabel(word)
        }
        if let shield = row.shield {
            let (symbol, tint) = Self.shield(shield.level)
            Image(systemName: symbol).font(.caption).foregroundStyle(tint)
                .help(shield.line)
                .accessibilityLabel(shield.line.replacingOccurrences(of: "\n", with: ", "))
        }
    }

    /// Rust names each booking's icon for GTK's icon theme; SF Symbols have
    /// their own.
    static func symbol(forBooking icon: String) -> String {
        switch icon {
        case "penguin-mail-bed-symbolic": "bed.double"
        case "penguin-mail-plane-symbolic": "airplane"
        case "penguin-mail-parcel-symbolic": "shippingbox"
        case "penguin-mail-train-symbolic": "tram"
        case "penguin-mail-car-symbolic": "car"
        case "penguin-mail-ticket-symbolic": "ticket"
        case "penguin-mail-receipt-symbolic": "doc.text"
        default: "shield"
        }
    }

    static func shield(_ level: ShieldKind) -> (String, Color) {
        switch level {
        case .full: ("checkmark.shield", .green)
        case .partial: ("shield.lefthalf.filled", .orange)
        case .warning: ("exclamationmark.shield", .red)
        }
    }
}

/// A row's face: the contact's photo or the sender's logo when Rust found
/// one, else Rust's initials on its hue.
struct FaceView: View {
    let avatar: AvatarData
    let faces: Faces
    let palette: [String]

    var body: some View {
        Group {
            if let face = faces.image(for: avatar), let image = NSImage(data: face.bytes) {
                Image(nsImage: image).resizable().scaledToFill()
            } else {
                ZStack {
                    Color(hex: Int(avatar.hue) < palette.count ? palette[Int(avatar.hue)] : "#6f8396")
                    Text(avatar.initials).font(.caption).fontWeight(.semibold).foregroundStyle(.white)
                }
            }
        }
        .frame(width: 32, height: 32)
        .clipShape(Circle())
        .accessibilityHidden(true)
        .task(id: avatar.faceEmail) { await faces.load(avatar) }
    }
}
