import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The last page: the account is added and its first download runs.
struct AddedPage: View {
    let setup: AccountSetup

    var body: some View {
        VStack(spacing: 14) {
            if let added = setup.added {
                StampView(stamp: added.stamp, size: 48)
                Text(added.title).font(.title2.weight(.semibold))
                Text(added.lede)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                VStack(spacing: 8) {
                    ForEach(added.folders, id: \.title) { folder in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(folder.title)
                                Spacer()
                                Text(folder.line).foregroundStyle(.secondary)
                            }
                            ProgressView(value: Double(folder.fraction ?? 0))
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                Text(added.note).font(.caption).foregroundStyle(.secondary)
            } else {
                ProgressView()
            }
            Spacer(minLength: 0)
            HStack {
                Button(tr("Add Another Account")) { Task { await setup.addAnother() } }
                Button(tr("Open Inbox")) { setup.openAddedInbox() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(24)
    }
}
