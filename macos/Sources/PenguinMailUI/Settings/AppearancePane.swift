import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Appearance: the style, the text size, the language and the rest as Rust
/// lists them, then Never Translate as a disclosure of switches.
struct AppearancePane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            PaneForm(
                groups: model.appearance,
                setSwitch: { key, on in Task { await model.set(key, on: on, in: .appearance) } },
                choose: { key, index in Task { await model.choose(key, index, in: .appearance) } })
            if let holidays = model.holidays {
                HolidaysSection(holidays: holidays) { key, on in
                    Task { await model.set(key, on: on, in: .appearance) }
                }
            }
            if !model.neverTranslate.isEmpty {
                Section {
                    DisclosureGroup {
                        ForEach(model.neverTranslate, id: \.code) { language in
                            Toggle(
                                language.name,
                                isOn: Binding(
                                    get: { language.never },
                                    set: { on in
                                        Task { await model.setNeverTranslate(language.code, on) }
                                    }))
                        }
                    } label: {
                        LabeledRow(
                            title: tr("Never Translate"),
                            line: tr("Messages in these languages get no offer to translate them")
                        ) { EmptyView() }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .task { await model.load(.appearance) }
    }
}
