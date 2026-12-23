import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The Custom repeat page: every N days, weeks, months or years, the
/// weekdays of a weekly one, how it stops, and Rust's sentence for it.
struct RepeatSheet: View {
    let editor: EventEditorModel
    @State private var page: CustomRepeatData

    init(editor: EventEditorModel, seed: CustomRepeatData) {
        self.editor = editor
        _page = State(initialValue: seed)
    }

    private var words: String { customRepeatWords(custom: page) }

    var body: some View {
        VStack(spacing: 0) {
            Text(tr("Custom Repeat")).font(.headline).padding(.top, 14)
                .accessibilityAddTraits(.isHeader)
            Form {
                Section {
                    LabeledContent(tr("Every")) {
                        Stepper(
                            "\(page.every)",
                            value: Binding(
                                get: { Int(page.every) },
                                set: { page.every = UInt32(min(max($0, 1), 99)) }),
                            in: 1...99
                        )
                        .accessibilityLabel(tr("Every"))
                    }
                    Picker(tr("Unit"), selection: $page.unit) {
                        ForEach(Array(customRepeatUnits(every: page.every).enumerated()), id: \.offset) {
                            index, title in
                            Text(title).tag(Self.units[index])
                        }
                    }
                    if page.unit == .week {
                        HStack(spacing: 4) {
                            Text(tr("On"))
                            Spacer()
                            ForEach(page.days.indices, id: \.self) { index in
                                Toggle(isOn: $page.days[index].on) {
                                    Text(page.days[index].letter).frame(width: 18)
                                }
                                .toggleStyle(.button)
                                .accessibilityLabel(page.days[index].title)
                            }
                        }
                    }
                }
                Section(tr("Stops")) {
                    Picker("", selection: $page.ends) {
                        Text(tr("Never")).tag(RepeatEndKind.never)
                        Text(tr("On a date")).tag(RepeatEndKind.onDate)
                        Text(tr("After")).tag(RepeatEndKind.afterTimes)
                    }
                    .pickerStyle(.radioGroup).labelsHidden()
                    if page.ends == .onDate {
                        DatePicker(
                            tr("End date of the repeat"),
                            selection: Binding(
                                get: { EventEditorModel.date(of: page.until ?? editor.form.startDay) },
                                set: { page.until = EventEditorModel.day(of: $0) }),
                            displayedComponents: .date)
                    }
                    if page.ends == .afterTimes {
                        Stepper(
                            value: Binding(
                                get: { Int(page.times) }, set: { page.times = UInt32(min(max($0, 1), 999)) }),
                            in: 1...999
                        ) {
                            Text("\(page.times) \(trPlural(one: "time", many: "times", n: page.times))")
                        }
                        .accessibilityLabel(tr("Number of times"))
                    }
                }
                Section { Text(words).foregroundStyle(.secondary) }
            }
            .formStyle(.grouped)
            Divider()
            HStack {
                Button(tr("Cancel")) { editor.cancelCustom() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button(tr("Done")) {
                    editor.custom = page
                    editor.doneCustom()
                }
                .keyboardShortcut(.defaultAction).seasonFilled()
            }
            .padding(12)
        }
        .frame(width: 420, height: 480)
    }

    static let units: [RepeatUnitKind] = [.day, .week, .month, .year]
}
