import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The popover an event opens: Rust's rows in GTK's order, from the color bar
/// and title to Edit and Delete. Rust says which rows show, in what words
/// and where the focus starts; this draws them and hands back what was
/// pressed.
struct EventPopoverView: View {
    @Environment(\.accent) private var accent
    @Bindable var model: EventPopover
    @FocusState private var focus: Field?
    @State private var customTime = Date()
    @State private var customizing = false

    private enum Field: Hashable {
        case answer, place, join, edit
    }

    private var details: EventDetailsData { model.details }
    private var tint: Color { details.color.isEmpty ? accent : Color(hex: details.color) }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 8) {
                RoundedRectangle(cornerRadius: 2).fill(tint).frame(width: 4)
                VStack(alignment: .leading, spacing: 2) {
                    Text(details.title).font(.headline).textSelection(.enabled)
                    Text(details.when).foregroundStyle(.secondary)
                    if let repeats = details.repeats {
                        Label(repeats, systemImage: "repeat").font(.callout).foregroundStyle(.secondary)
                    }
                    Label(details.calendar, systemImage: "calendar").font(.callout).foregroundStyle(.secondary)
                    if let kind = details.kind {
                        Text(kind).font(.callout).foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 8)
                if details.edit {
                    Button(tr("Edit")) { model.edit() }
                        .focused($focus, equals: .edit)
                        .accessibilityLabel(tr("Edit"))
                }
                if let delete = details.delete {
                    Button {
                        Task { await model.delete() }
                    } label: {
                        Image(systemName: "trash")
                    }
                    .help(delete)
                    .accessibilityLabel(delete)
                }
            }
            if let place = details.place {
                Button {
                    model.open(place.url)
                } label: {
                    Label(place.title, systemImage: "mappin.and.ellipse")
                }
                .buttonStyle(.link)
                .focused($focus, equals: .place)
                .accessibilityLabel(place.spoken)
            }
            if let join = details.join {
                Button {
                    model.open(join.url)
                } label: {
                    Label(join.title, systemImage: "video")
                }
                .buttonStyle(.borderedProminent).seasonFilled()
                .focused($focus, equals: .join)
                .accessibilityLabel(join.spoken)
            }
            if let people = details.people {
                Label(people, systemImage: "person.2").font(.callout)
            }
            if !details.guests.isEmpty { guests }
            if !details.notes.isEmpty { notes }
            if !details.files.isEmpty { files }
            if let answers = details.answers { answerRows(answers) }
            if model.mail != nil {
                Button {
                    model.openMail()
                } label: {
                    Label(tr("Open the invitation in Mail"), systemImage: "envelope")
                }
                .buttonStyle(.link)
            }
        }
        .padding(14)
        .frame(width: 340, alignment: .leading)
        .onAppear { focus = Self.field(details.focus) }
    }

    private static func field(_ focus: DetailsFocusKind) -> Field? {
        switch focus {
        case .answer: .answer
        case .place: .place
        case .join: .join
        case .edit: .edit
        case .nothing: nil
        }
    }

    // MARK: The guests

    private var guests: some View {
        VStack(alignment: .leading, spacing: 3) {
            VStack(alignment: .leading, spacing: 3) {
                ForEach(Array(model.guestsShown.enumerated()), id: \.offset) { _, guest in
                    HStack(spacing: 6) {
                        Image(systemName: Self.symbol(guest.answer))
                            .foregroundStyle(.secondary).frame(width: 16)
                        Text(guest.name).lineLimit(1)
                        Spacer(minLength: 0)
                    }
                    .font(.callout)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(guest.spoken)
                }
            }
            .scrolls(past: 180)
            if let more = details.guestsMore, !model.showAllGuests {
                Button(tr("Show all")) { model.showAllGuests = true }
                    .buttonStyle(.link).font(.callout)
                    .accessibilityLabel(tr("Show all guests"))
                    .accessibilityValue(more)
            }
        }
    }

    static func symbol(_ answer: InvitationAnswerKind?) -> String {
        switch answer {
        case .yes?: "checkmark.circle"
        case .maybe?: "questionmark.circle"
        case .no?: "xmark.circle"
        case nil: "circle.dotted"
        }
    }

    // MARK: The notes

    private var notes: some View {
        VStack(alignment: .leading, spacing: 3) {
            ScrollView {
                Text(attributed(model.notes)).font(.callout).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .environment(
                        \.openURL,
                        OpenURLAction { url in
                            model.open(url.absoluteString)
                            return .handled
                        })
            }
            .frame(maxHeight: model.showMoreNotes ? 320 : nil)
            .fixedSize(horizontal: false, vertical: !model.showMoreNotes)
            if details.notesShort != nil, !model.showMoreNotes {
                Button(tr("Show more")) { model.showMoreNotes = true }
                    .buttonStyle(.link).font(.callout)
                    .accessibilityLabel(tr("Show more of the notes"))
            }
        }
    }

    private func attributed(_ runs: [NoteRunData]) -> AttributedString {
        var out = AttributedString()
        for run in runs {
            var piece = AttributedString(run.text)
            if let link = run.link, let url = URL(string: link) { piece.link = url }
            out += piece
        }
        return out
    }

    // MARK: The files

    private var files: some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(Array(details.files.enumerated()), id: \.offset) { _, file in
                if let url = file.url {
                    Button {
                        model.open(url)
                    } label: {
                        Label(file.title, systemImage: "doc")
                    }
                    .buttonStyle(.link)
                    .help(tr("Open in Browser"))
                    .accessibilityLabel(file.spoken)
                } else {
                    VStack(alignment: .leading, spacing: 0) {
                        Label(file.title, systemImage: "doc")
                        if let note = file.note {
                            Text(note).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    .font(.callout)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(file.spoken)
                }
            }
        }
    }

    // MARK: The answers

    @ViewBuilder
    private func answerRows(_ answers: EventAnswersData) -> some View {
        Divider()
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                ForEach(Array(answers.buttons.enumerated()), id: \.offset) { index, button in
                    answerButton(button, first: index == 0)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(tr("Answer"))
            .accessibilityValue(answers.hint)
            if answers.takesNote {
                TextField(tr("Add a note"), text: $model.note)
                    .textFieldStyle(.roundedBorder)
            }
            if let unheard = answers.unheard {
                Text(unheard).font(.caption).foregroundStyle(.secondary)
            }
            if answers.propose { propose }
        }
    }

    @ViewBuilder
    private func answerButton(_ button: EventAnswerData, first: Bool) -> some View {
        let press: () -> Void = { Task { await model.answer(button.kind) } }
        if button.filled {
            Button(button.title, action: press).buttonStyle(.borderedProminent).seasonFilled()
                .focused($focus, equals: .answer)
                .accessibilityLabel(button.spoken)
        } else {
            Button(button.title, action: press).buttonStyle(.bordered)
                .focused($focus, equals: first ? .answer : nil)
                .accessibilityLabel(button.spoken)
        }
    }

    private var propose: some View {
        Menu(tr("Propose New Time")) {
            ForEach(Array(model.times.enumerated()), id: \.offset) { _, time in
                Button(time.label) { Task { await model.propose(at: time.at) } }
            }
            Divider()
            Button(tr("Custom…")) { customizing = true }
        }
        .menuStyle(.borderlessButton).fixedSize()
        .task { await model.loadTimes() }
        .popover(isPresented: $customizing) {
            VStack(spacing: 8) {
                DatePicker("", selection: $customTime).labelsHidden()
                Button(tr("Propose New Time")) {
                    customizing = false
                    Task { await model.propose(at: Int64(customTime.timeIntervalSince1970 * 1000)) }
                }
                .keyboardShortcut(.defaultAction).seasonFilled()
            }
            .padding(12)
        }
    }
}

/// What opens an event's popover where a block, a chip or a row sits: the
/// popover is the model's, so only the block whose event it shows draws it.
struct EventPopoverHost: ViewModifier {
    let spot: EventSpotData
    @Environment(CalendarModel.self) private var calendar: CalendarModel?

    func body(content: Content) -> some View {
        if let calendar {
            content
            .onDeleteCommand { Task { _ = await calendar.delete(spot) } }
            .popover(
                isPresented: Binding(
                    get: { calendar.popover?.details.spot == spot },
                    set: { if !$0, let shown = calendar.popover { calendar.closePopover(shown) } }),
                arrowEdge: .trailing
            ) {
                if let shown = calendar.popover { EventPopoverView(model: shown) }
            }
        } else {
            content
        }
    }
}

extension View {
    /// Draws the popover of `spot` anchored here while it is the event shown.
    func eventPopover(_ spot: EventSpotData) -> some View {
        modifier(EventPopoverHost(spot: spot))
    }
}

/// The events a "N more" card hides, listed in a popover. A row opens its
/// event's own popover.
struct MoreEventsView: View {
    let more: MoreEvents
    let open: (EventSpotData) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(more.rows.enumerated()), id: \.offset) { _, row in
                AgendaRowView(row: row, open: open)
            }
        }
        .padding(.vertical, 6)
        .scrolls(past: 420)
        .frame(width: 320)
    }
}

/// Draws a "N more" card's list anchored here while it is the one shown.
struct MoreEventsHost: ViewModifier {
    let card: MoreCardData
    @Environment(CalendarModel.self) private var calendar: CalendarModel?

    func body(content: Content) -> some View {
        if let calendar {
            content.popover(
                isPresented: Binding(
                    get: { calendar.more?.card == card },
                    set: { if !$0 { calendar.closeMore() } })
            ) {
                if let more = calendar.more {
                    MoreEventsView(more: more) { spot in
                        calendar.closeMore()
                        Task { await calendar.show(spot) }
                    }
                }
            }
        } else {
            content
        }
    }
}
