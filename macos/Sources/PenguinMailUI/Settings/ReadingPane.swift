import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Reading: the inbox, bookings, images and receipts as Rust lists them,
/// then the senders whose images load without asking and the message
/// actions.
struct ReadingPane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            PaneForm(
                groups: model.reading,
                setSwitch: { key, on in Task { await model.set(key, on: on, in: .reading) } },
                choose: { key, index in Task { await model.choose(key, index, in: .reading) } })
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
            MessageActionsGroup(model: model.actions)
        }
        .formStyle(.grouped)
        .task { await model.load(.reading) }
    }
}
