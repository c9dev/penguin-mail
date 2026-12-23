import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The event editor: a sheet with a grouped form, in Calendar.app's order.
/// Rust says which rows show, what each reads and which parts the person
/// may not change (a guest of someone else's event); this draws them and
/// hands every pick back.
struct EventEditorSheet: View {
    @Environment(\.accent) private var accent
    @Bindable var editor: EventEditorModel
    /// The sheet's height; a render of every row asks for more.
    var height: CGFloat = 660
    @FocusState private var titleFocused: Bool
    @State private var zoneShown = false

    private var form: EventFormData { editor.form }

    private func locked(_ part: EventPartKind) -> Bool { form.locked.contains(part) }

    var body: some View {
        VStack(spacing: 0) {
            Text(form.heading).font(.headline).padding(.top, 14).padding(.bottom, 4)
                .accessibilityAddTraits(.isHeader)
            Form {
                if let line = form.organizer {
                    Section { Text(line).foregroundStyle(.secondary) }
                }
                titleSection
                if let declines = form.declines { declineSection(declines) }
                whenSection
                repeatSection
                calendarSection
                if !form.typed {
                    Section {
                        TextField(tr("Place"), text: $editor.place)
                            .disabled(locked(.place))
                    }
                    EditorGuestsSections(editor: editor)
                }
                EditorRemindersSection(editor: editor)
                EditorNotesSection(editor: editor)
                if !form.typed { EditorFilesSection(editor: editor) }
                EditorMoreSection(editor: editor)
            }
            .formStyle(.grouped)
            Divider()
            HStack {
                Button(tr("Cancel")) { editor.cancel() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button(tr("Save")) { Task { await editor.save() } }
                    .keyboardShortcut(.defaultAction).seasonFilled()
                    .disabled(!editor.canSave || editor.saving)
            }
            .padding(12)
        }
        .frame(width: 520, height: height)
        .onAppear { titleFocused = true }
        .sheet(
            isPresented: Binding(
                get: { editor.custom != nil }, set: { if !$0 { editor.cancelCustom() } })
        ) {
            if let seed = editor.custom { RepeatSheet(editor: editor, seed: seed) }
        }
    }

    // MARK: What

    private var titleSection: some View {
        Section {
            TextField(form.titlePlaceholder, text: $editor.title)
                .focused($titleFocused)
                .disabled(locked(.title))
                .onSubmit { if editor.canSave { Task { await editor.save() } } }
            if let kind = form.kind {
                Picker(
                    tr("Type"),
                    selection: Binding(
                        get: { Int(kind) }, set: { editor.setKind($0) })
                ) {
                    ForEach(Array(form.kinds.enumerated()), id: \.offset) { index, type in
                        Text(type.title).tag(index)
                    }
                }
                .disabled(!form.kindEnabled)
                if let note = form.kindNote {
                    Text(note).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
    }

    private func declineSection(_ declines: FormDeclinesData) -> some View {
        Section(tr("Meetings")) {
            Picker(
                tr("Decline"),
                selection: Binding(
                    get: { Int(declines.picked) }, set: { editor.setDeclines($0) })
            ) {
                ForEach(Array(declines.titles.enumerated()), id: \.offset) { index, title in
                    Text(title).tag(index)
                }
            }
            TextField(tr("Message"), text: $editor.declineMessage)
                .disabled(declines.picked == 0)
        }
    }

    // MARK: When

    private var whenSection: some View {
        Section {
            if !form.typed {
                Toggle(
                    tr("All day"),
                    isOn: Binding(get: { form.allDay }, set: { editor.setAllDay($0) })
                )
                .disabled(locked(.when))
            }
            moment(
                tr("Starts"), day: form.startDay, minutes: form.startMinutes, tag: form.startTag,
                dateName: tr("Start date"), timeName: tr("Start time")
            ) { day, minutes in editor.setStart(day: day, minutes: minutes) }
            moment(
                tr("Ends"), day: form.endDay, minutes: form.endMinutes, tag: form.endTag,
                dateName: tr("End date"), timeName: tr("End time")
            ) { day, minutes in editor.setEnd(day: day, minutes: minutes) }
            if let zone = form.zone {
                LabeledContent(tr("Time zone")) {
                    Button(zone.title) { zoneShown = true }
                        .disabled(locked(.zone))
                        .popover(isPresented: $zoneShown) { ZonePicker(editor: editor, shown: $zoneShown) }
                        .accessibilityLabel(tr("Time zone"))
                        .accessibilityValue(zone.title)
                }
            }
        }
    }

    private func moment(
        _ title: String, day: String, minutes: UInt32, tag: String?, dateName: String,
        timeName: String, set: @escaping (String, UInt32) -> Void
    ) -> some View {
        LabeledContent(title) {
            HStack(spacing: 8) {
                DatePicker(
                    dateName,
                    selection: Binding(
                        get: { EventEditorModel.date(of: day) },
                        set: { set(EventEditorModel.day(of: $0), minutes) }),
                    displayedComponents: .date
                )
                .labelsHidden()
                .accessibilityLabel(dateName)
                if !form.allDay {
                    Picker(
                        timeName,
                        selection: Binding(get: { minutes }, set: { set(day, $0) })
                    ) {
                        ForEach(form.times, id: \.minutes) { time in
                            Text(time.title).tag(time.minutes)
                        }
                    }
                    .labelsHidden()
                    .fixedSize()
                    .accessibilityLabel(timeName)
                }
                if let tag {
                    Text(tag).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .disabled(locked(.when))
    }

    // MARK: Where

    private var repeatSection: some View {
        Section {
            Picker(
                tr("Repeats"),
                selection: Binding(
                    get: { Int(form.repeat) }, set: { editor.setRepeat($0) })
            ) {
                ForEach(Array(form.repeats.enumerated()), id: \.offset) { index, words in
                    Text(words).tag(index)
                }
            }
            .disabled(locked(.repeat))
            if let note = form.repeatNote {
                Text(note).font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder
    private var calendarSection: some View {
        Section {
            if form.calendarLocked || form.calendars.isEmpty {
                LabeledContent(tr("Calendar"), value: form.calendarName)
            } else {
                Picker(
                    tr("Calendar"),
                    selection: Binding(
                        get: { Int(form.calendar) }, set: { editor.setCalendar($0) })
                ) {
                    ForEach(Array(form.calendars.enumerated()), id: \.offset) { index, calendar in
                        HStack(spacing: 6) {
                            Circle()
                                .fill(calendar.color.isEmpty ? accent : Color(hex: calendar.color))
                                .frame(width: 9, height: 9)
                            VStack(alignment: .leading, spacing: 0) {
                                Text(calendar.name)
                                Text(calendar.detail).font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                        .tag(index)
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        }
    }
}

extension View {
    /// Puts the event editor's sheet over the window while one is open.
    func eventEditor(_ model: CalendarModel) -> some View {
        sheet(
            item: Binding(
                get: { model.editor },
                set: { if $0 == nil { model.editor?.cancel() } })
        ) { editor in
            EventEditorSheet(editor: editor)
                .interactiveDismissDisabled()
        }
    }
}
