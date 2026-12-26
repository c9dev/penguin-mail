import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The reminders: a row per reminder with a menu of Rust's times, By email
/// where the calendar sends one, Remove, Add Reminder, and Rust's sentence
/// while they are the calendar's own.
struct EditorRemindersSection: View {
    let editor: EventEditorModel

    private var form: EventFormData { editor.form }
    private var locked: Bool { form.locked.contains(.reminders) }

    var body: some View {
        Section(tr("Reminders")) {
            if let note = form.remindersNote {
                Text(note).font(.caption).foregroundStyle(.secondary)
            }
            ForEach(Array(form.reminders.enumerated()), id: \.offset) { index, reminder in
                HStack {
                    VStack(alignment: .leading, spacing: 0) {
                        Text(tr("Reminder"))
                        if reminder.byEmail {
                            Text(tr("By email")).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    Picker(
                        tr("Reminder"),
                        selection: Binding(
                            get: { reminder.minutes },
                            set: { editor.setReminder(index, minutes: $0, byEmail: reminder.byEmail) })
                    ) {
                        ForEach(reminder.choices, id: \.minutes) { choice in
                            Text(choice.title).tag(choice.minutes)
                        }
                    }
                    .labelsHidden().fixedSize()
                    .disabled(locked)
                    Button {
                        editor.removeReminder(index)
                    } label: {
                        Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .disabled(locked)
                    .accessibilityLabel(tr("Remove reminder"))
                }
            }
            Button {
                editor.addReminder()
            } label: {
                Label(tr("Add Reminder"), systemImage: "plus")
            }
            .disabled(locked)
        }
    }
}
