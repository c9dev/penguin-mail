import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The invitation above a message: title and time, who organizes, who is
/// coming, what else is on, and the buttons. Rust words every line and
/// says which buttons show; this draws them and sends the presses back.
struct EventCard: View {
    @Environment(\.accent) private var accent
    let card: InvitationCardData
    let model: EventCardActions
    @State private var series = false
    @State private var note = ""
    @State private var noting = false
    @State private var proposing = false
    @State private var proposedTime = Date.now
    @State private var chosen = 0
    @State private var picked: Set<UInt32> = []

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let news = card.news {
                Text(news.line)
                    .font(.callout)
                    .foregroundStyle(news.tone == .cancelled ? Color.red : Color.orange)
            }
            HStack(alignment: .top, spacing: 10) {
                RoundedRectangle(cornerRadius: 2).fill(accent).frame(width: 4)
                VStack(alignment: .leading, spacing: 3) {
                    Text(card.title).font(.headline)
                    if let when = card.when { Text(when).foregroundStyle(.secondary) }
                    if let meta = card.meta { Text(meta).font(.caption).foregroundStyle(.secondary) }
                    if let guests = card.guests {
                        Menu(guests.label) {
                            ForEach(Array(guests.rows.enumerated()), id: \.offset) { _, row in
                                Text(row.line)
                            }
                        }
                        .menuStyle(.borderlessButton)
                        .fixedSize()
                        .help(guests.summary)
                    }
                    if let clash = card.clash, card.strip == nil {
                        Text(clash).font(.caption).foregroundStyle(.orange)
                    }
                }
                Spacer()
                if let join = card.join {
                    Button(join.label) { model.open(join.link) }
                }
            }
            if let strip = card.strip { DayStrip(strip: strip) }
            if !card.events.isEmpty { fileEvents }
            if card.answerable { answers }
            actions
            if let went = card.went {
                Text(went).font(.caption).foregroundStyle(.secondary)
            }
            if card.access {
                Button(tr("Grant Access")) { model.grantAccess() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
            }
        }
        .padding(10)
        .background(.bar)
        .accessibilityElement(children: .contain)
    }

    private var fileEvents: some View {
        VStack(alignment: .leading) {
            ForEach(Array(card.events.enumerated()), id: \.offset) { index, line in
                Toggle(
                    line,
                    isOn: Binding(
                        get: { picked.isEmpty || picked.contains(UInt32(index)) },
                        set: { on in
                            if picked.isEmpty { picked = Set((0..<card.events.count).map { UInt32($0) }) }
                            if on { picked.insert(UInt32(index)) } else { picked.remove(UInt32(index)) }
                        }))
            }
        }
    }

    private var answers: some View {
        VStack(alignment: .leading, spacing: 6) {
            if card.reach {
                Picker(tr("What the answer covers"), selection: $series) {
                    Text(tr("This Event")).tag(false)
                    Text(tr("All Events")).tag(true)
                }
                .pickerStyle(.segmented)
                .frame(maxWidth: 260)
            }
            if noting {
                TextField(tr("Add a note"), text: $note)
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel(tr("Note with your answer"))
            }
            HStack {
                ForEach(card.answers, id: \.kind) { button in
                    Button(label(button.kind)) {
                        model.answer(button.kind, series, noting && !note.isEmpty ? note : nil)
                    }
                    .buttonStyle(.bordered)
                    .tint(button.filled ? accent : nil)
                    .accessibilityAddTraits(button.pressed ? .isSelected : [])
                }
                Menu(tr("More Answers")) {
                    Button(tr("Add a Note")) { noting.toggle() }
                    if !card.proposals.isEmpty {
                        Divider()
                        ForEach(Array(card.proposals.enumerated()), id: \.offset) { _, proposal in
                            Button(proposal.label) {
                                if let at = proposal.at {
                                    model.propose(Date(timeIntervalSince1970: Double(at) / 1000), series)
                                } else {
                                    proposing = true
                                }
                            }
                        }
                    }
                }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .accessibilityLabel(tr("More Answers"))
            }
        }
        .popover(isPresented: $proposing) {
            VStack(alignment: .leading, spacing: 8) {
                Text(tr("Propose New Time")).font(.headline)
                DatePicker("", selection: $proposedTime).labelsHidden()
                HStack {
                    Spacer()
                    Button(tr("Cancel")) { proposing = false }
                    Button(tr("Propose")) {
                        proposing = false
                        model.propose(proposedTime, series)
                    }
                    .keyboardShortcut(.defaultAction).seasonFilled()
                }
            }
            .padding()
        }
    }

    @ViewBuilder private var actions: some View {
        if card.calendar == .show {
            Button(tr("Show in Calendar")) { model.showInCalendar() }
        }
        if card.calendar == .add && model.canAdd {
            HStack {
                if card.targets.count > 1 {
                    Picker(tr("Calendar to add to"), selection: $chosen) {
                        ForEach(Array(card.targets.enumerated()), id: \.offset) { index, target in
                            Text(target.label).tag(index)
                        }
                    }
                    .frame(maxWidth: 220)
                }
                Button(tr("Add to Calendar")) {
                    if card.targets.isEmpty {
                        model.openInCalendar()
                    } else {
                        let target = card.targets[min(chosen, card.targets.count - 1)]
                        model.add(target, card.events.isEmpty ? [] : Array(picked))
                    }
                }
            }
        }
    }

    private func label(_ kind: InvitationAnswerKind) -> String {
        switch kind {
        case .yes: tr("Yes")
        case .maybe: tr("Maybe")
        case .no: tr("No")
        }
    }
}

/// What the card's buttons call, so a test can stand in for a conversation.
struct EventCardActions {
    var answer: (InvitationAnswerKind, Bool, String?) -> Void
    var propose: (Date, Bool) -> Void
    var add: (AddTargetData, [UInt32]) -> Void
    var openInCalendar: () -> Void
    var open: (String) -> Void
    var showInCalendar: () -> Void = {}
    var grantAccess: () -> Void = {}
    /// Whether Add to Calendar shows. A calendar file has nothing to hand
    /// to the desktop, so it shows the button only once there is a
    /// calendar to add to.
    var canAdd = true
}

/// The hours around the event, with the account's other events as blocks and
/// this one dashed until answered. Rust says where each block sits.
struct DayStrip: View {
    @Environment(\.accent) private var accent
    let strip: DayStripData

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(strip.heading).font(.caption).foregroundStyle(.secondary)
                Spacer()
                Text(strip.verdict)
                    .font(.caption)
                    .foregroundStyle(strip.clashes ? Color.orange : Color.green)
            }
            GeometryReader { proxy in
                let lanes = max(strip.lanes, 1)
                let height = proxy.size.height / CGFloat(lanes)
                ZStack(alignment: .topLeading) {
                    ForEach(Array(strip.hours.enumerated()), id: \.offset) { _, hour in
                        Rectangle()
                            .fill(Color.secondary.opacity(0.3))
                            .frame(width: 0.5)
                            .offset(x: proxy.size.width * hour.at)
                    }
                    ForEach(Array(strip.blocks.enumerated()), id: \.offset) { _, block in
                        let width = max(proxy.size.width * (block.to - block.from), 3)
                        RoundedRectangle(cornerRadius: 4)
                            .fill(color(block).opacity(block.this ? 0.15 : 0.35))
                            .overlay {
                                RoundedRectangle(cornerRadius: 4)
                                    .strokeBorder(
                                        color(block),
                                        style: StrokeStyle(lineWidth: 1, dash: block.this ? [3, 2] : []))
                            }
                            .overlay(alignment: .leading) {
                                if width > 64 {
                                    Text(block.title).font(.caption2).lineLimit(1).padding(.horizontal, 3)
                                }
                            }
                            .frame(width: width, height: height - 2)
                            .offset(x: proxy.size.width * block.from, y: height * CGFloat(block.lane))
                    }
                }
            }
            .frame(height: CGFloat(max(strip.lanes, 1)) * 24)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(strip.heading)
            .accessibilityValue(strip.verdict)
        }
    }

    private func color(_ block: StripBlockData) -> Color {
        guard block.colour.hasPrefix("#"), block.colour.count == 7,
            let value = UInt32(block.colour.dropFirst(), radix: 16)
        else { return accent }
        return Color(
            red: Double((value >> 16) & 255) / 255, green: Double((value >> 8) & 255) / 255,
            blue: Double(value & 255) / 255)
    }
}

/// The Undo a report offers, for a few seconds.
struct CardUndoBar: View {
    let note: CardUndo
    let undo: () -> Void
    let dismiss: () -> Void

    var body: some View {
        HStack {
            Text(note.line)
            Spacer()
            Button(tr("Undo"), action: undo)
            Button(action: dismiss) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .accessibilityLabel(tr("Cancel"))
        }
        .padding(8)
        .background(.bar)
        .task(id: note.token) {
            try? await Task.sleep(for: .seconds(10))
            dismiss()
        }
    }
}
