import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Privacy: what was kept from senders, then what a sender can learn and
/// the senders whose images load without asking.
struct PrivacyPane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            if let counts = model.privacyCounts {
                Section(counts.since) {
                    ForEach(counts.rows, id: \.title) { row in
                        LabeledRow(title: row.title, line: row.line) {
                            Text(row.count).fontWeight(.semibold)
                        }
                        .accessibilityElement(children: .combine)
                    }
                    LabeledRow(title: counts.note, line: nil) {
                        Button(counts.startAgain) {
                            Task { await model.startPrivacyAgain() }
                        }
                    }
                }
            }
            PaneForm(
                groups: model.privacy,
                setSwitch: { key, on in Task { await model.set(key, on: on, in: .privacy) } },
                choose: { key, index in Task { await model.choose(key, index, in: .privacy) } })
            if let senders = model.imageSenders {
                Section {
                    DisclosureGroup {
                        ForEach(senders.rows, id: \.sender) { entry in
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(entry.sender)
                                    Text(entry.line).font(.callout).foregroundStyle(.secondary)
                                }
                                Spacer()
                                Button {
                                    Task { await model.forgetImageSender(entry.sender) }
                                } label: {
                                    Image(systemName: "trash")
                                }
                                .buttonStyle(.borderless)
                                .help(senders.removeTip)
                                .accessibilityLabel(entry.removeName)
                            }
                        }
                    } label: {
                        LabeledRow(title: senders.title, line: senders.summary) { EmptyView() }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .task { await model.load(.privacy) }
    }
}
