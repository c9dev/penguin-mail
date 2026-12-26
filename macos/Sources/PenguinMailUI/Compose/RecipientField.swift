import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import UniformTypeIdentifiers

/// A chip being dragged to another field of its own composer. Its place says
/// nothing in another composer's window, which leaves it alone.
struct ChipDrag: Codable, Transferable {
    var composer: UInt64
    var field: Int
    var index: Int

    static var transferRepresentation: some TransferRepresentation {
        CodableRepresentation(contentType: .json)
    }
}

extension RecipientField {
    var number: Int {
        switch self {
        case .to: 0
        case .cc: 1
        case .bcc: 2
        }
    }

    init(number: Int) {
        self = [.to, .cc, .bcc][min(max(number, 0), 2)]
    }
}

/// Lays children out left to right and wraps them, with the last child
/// (the entry) taking what is left of the line.
struct Wrapping: Layout {
    var spacing: CGFloat = 4

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(width: proposal.width ?? 400, subviews: subviews).size
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        let laid = arrange(width: bounds.width, subviews: subviews)
        for (index, frame) in laid.frames.enumerated() {
            subviews[index].place(
                at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY),
                proposal: ProposedViewSize(frame.size))
        }
    }

    private func arrange(width: CGFloat, subviews: Subviews) -> (size: CGSize, frames: [CGRect]) {
        var frames: [CGRect] = []
        var x: CGFloat = 0
        var y: CGFloat = 0
        var row: CGFloat = 0
        for (index, view) in subviews.enumerated() {
            let last = index == subviews.count - 1
            var size = view.sizeThatFits(.unspecified)
            if last { size.width = max(120, min(size.width, width)) }
            if x > 0, x + size.width > width {
                x = 0
                y += row + spacing
                row = 0
            }
            if last { size.width = max(120, width - x) }
            frames.append(CGRect(origin: CGPoint(x: x, y: y), size: size))
            x += size.width + spacing
            row = max(row, size.height)
        }
        return (CGSize(width: width, height: y + row), frames)
    }
}

/// One address row: chips, then the entry the next address is typed in,
/// with the suggestion list under it while a word is being typed.
struct RecipientRow: View {
    @Bindable var field: Recipients
    let model: ComposeModel
    let title: String
    @FocusState private var focused: Bool
    @State private var height: CGFloat = 28

    var body: some View {
        Wrapping {
            ForEach(Array(field.chips.enumerated()), id: \.offset) { index, chip in
                ChipView(chip: chip, selected: field.selected == index) {
                    field.selected = index
                    focused = true
                } remove: {
                    field.remove(at: index)
                }
                .draggable(
                    ChipDrag(composer: model.composer, field: field.field.number, index: index))
                .contextMenu {
                    ForEach(model.mail.recipientMoves(here: field.field), id: \.field) { move in
                        Button(move.title) {
                            model.move(chip: index, from: field.field, to: move.field)
                        }
                    }
                }
                .accessibilityAction(named: Text(tr("Remove"))) { field.remove(at: index) }
                .accessibilityActions {
                    ForEach(model.mail.recipientMoves(here: field.field), id: \.field) { move in
                        Button(move.title) {
                            model.move(chip: index, from: field.field, to: move.field)
                        }
                    }
                }
            }
            TextField(title, text: $field.typing, prompt: Text(verbatim: ""))
                .textFieldStyle(.plain)
                .labelsHidden()
                .focused($focused)
                .accessibilityLabel(title)
                .onSubmit { Task { await field.submit() } }
                .onKeyPress(.downArrow) { unlessComposing { arrow(1) } }
                .onKeyPress(.upArrow) { unlessComposing { arrow(-1) } }
                .onKeyPress(.escape) { unlessComposing(dismiss) }
                .onKeyPress(.tab) { unlessComposing(tab) }
                .onKeyPress(.leftArrow) { unlessComposing(left) }
                .onKeyPress(.delete) { unlessComposing { delete(backspace: true) } }
                .onKeyPress(.deleteForward) { unlessComposing { delete(backspace: false) } }
        }
        .onChange(of: focused) { _, now in
            if !now {
                field.commit()
                field.closeSuggestions()
            }
        }
        .dropDestination(for: ChipDrag.self) { drops, _ in
            drops.reduce(false) { model.take($1, into: field.field) || $0 }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
        .overlay(alignment: .topLeading) {
            if !field.suggestions.isEmpty {
                // Under the last line of chips, however many there are.
                Suggestions(field: field)
                    .offset(y: height + 2)
            }
        }
        .zIndex(field.suggestions.isEmpty ? 0 : 1)
    }

    /// A key pressed while an input method composes, as Japanese does,
    /// belongs to its candidates: it must not pick a person or take a chip.
    private func unlessComposing(_ act: () -> KeyPress.Result) -> KeyPress.Result {
        Self.composing(NSApp.keyWindow?.firstResponder) ? .ignored : act()
    }

    static func composing(_ responder: NSResponder?) -> Bool {
        (responder as? NSTextView)?.hasMarkedText() ?? false
    }

    private func arrow(_ delta: Int) -> KeyPress.Result {
        guard !field.suggestions.isEmpty else { return .ignored }
        field.step(delta)
        return .handled
    }

    private func dismiss() -> KeyPress.Result {
        guard !field.suggestions.isEmpty else { return .ignored }
        field.closeSuggestions()
        return .handled
    }

    private func tab() -> KeyPress.Result {
        if field.isLookingUp {
            Task { await field.submit() }
            return .handled
        }
        if let row = field.chosen, !field.suggestions.isEmpty {
            field.pick(row)
            return .handled
        }
        field.commit()
        return .ignored
    }

    /// Left at the start of the entry steps onto the last chip.
    private func left() -> KeyPress.Result {
        guard field.typing.isEmpty, !field.chips.isEmpty else { return .ignored }
        if let at = field.selected, at > 0 {
            field.selected = at - 1
        } else if field.selected == nil {
            field.selectLast()
        }
        return .handled
    }

    private func delete(backspace: Bool) -> KeyPress.Result {
        if field.selected != nil {
            field.removeSelected(backspace: backspace)
            return .handled
        }
        if backspace, field.typing.isEmpty, !field.chips.isEmpty {
            field.selectLast()
            return .handled
        }
        return .ignored
    }
}

private struct ChipView: View {
    let chip: ChipData
    let selected: Bool
    let select: () -> Void
    let remove: () -> Void

    var body: some View {
        HStack(spacing: 3) {
            Text(chip.shown)
                .lineLimit(1)
                .truncationMode(.middle)
                .help(chip.email)
            Button(action: remove) {
                Label(fill(tr("Remove {recipient}"), ["recipient": chip.shown]), systemImage: "xmark")
                    .labelStyle(.iconOnly)
                    .font(.caption2)
            }
            .buttonStyle(.borderless)
            .accessibilityHidden(true)
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 2)
        .foregroundStyle(chip.valid ? Color.primary : Color.red)
        .background(
            selected ? AnyShapeStyle(.tint.opacity(0.35)) : AnyShapeStyle(.quaternary),
            in: Capsule()
        )
        .overlay { if !chip.valid { Capsule().strokeBorder(.red.opacity(0.6)) } }
        .onTapGesture(perform: select)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(chip.spoken)
        .accessibilityHint(tr("Press Delete to remove"))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct Suggestions: View {
    @Bindable var field: Recipients

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(field.suggestions.enumerated()), id: \.offset) { index, person in
                Button {
                    field.pick(index)
                } label: {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(person.name ?? person.email).fontWeight(.medium)
                        HStack(spacing: 8) {
                            if person.name != nil { Text(person.email) }
                            Text(person.cue)
                        }
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(index == field.chosen ? AnyShapeStyle(.tint.opacity(0.25)) : AnyShapeStyle(.clear))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(
                    "\(person.name ?? person.email), \(person.email), \(person.spoken)")
            }
        }
        .frame(width: 380)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.separator))
        .shadow(radius: 6, y: 2)
    }
}
