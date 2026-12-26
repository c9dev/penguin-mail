import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Calendar: reminders, the week and the clock as Rust lists them, then
/// the working day as two hour pickers and seven day toggles named by the
/// whole day.
struct CalendarPane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            PaneForm(
                groups: model.calendar,
                setSwitch: { key, on in Task { await model.set(key, on: on, in: .calendar) } },
                choose: { key, index in Task { await model.choose(key, index, in: .calendar) } })
            if let hours = model.workingHours {
                Section(hours.title) {
                    Text(hours.words).foregroundStyle(.secondary)
                    Picker(
                        tr("Starts"),
                        selection: Binding(
                            get: { hours.start },
                            set: { hour in Task { await model.setWorkingStart(hour) } })
                    ) {
                        ForEach(hours.starts, id: \.value) { Text($0.label).tag($0.value) }
                    }
                    Picker(
                        tr("Ends"),
                        selection: Binding(
                            get: { hours.end },
                            set: { hour in Task { await model.setWorkingEnd(hour) } })
                    ) {
                        ForEach(hours.ends, id: \.value) { Text($0.label).tag($0.value) }
                    }
                    HStack {
                        ForEach(Array(hours.days.enumerated()), id: \.offset) { index, day in
                            Toggle(
                                day.initial,
                                isOn: Binding(
                                    get: { day.on },
                                    set: { on in Task { await model.setWorkingDay(UInt32(index), on) } })
                            )
                            .toggleStyle(.button)
                            .accessibilityLabel(day.name)
                            .help(day.name)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .task { await model.load(.calendar) }
    }
}
