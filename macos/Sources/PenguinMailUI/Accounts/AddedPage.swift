import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The last page: the account is added and its first download runs. When
/// Google's page left features unticked, it offers Grant Access instead.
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
                if added.withheld.isEmpty {
                    folders(added)
                } else {
                    grant(added)
                }
                Text(added.note).font(.caption).foregroundStyle(.secondary)
            } else {
                ProgressView()
            }
            Spacer(minLength: 0)
            buttons
        }
        .padding(24)
    }

    @ViewBuilder private var buttons: some View {
        if case .added(let account) = setup.page, !setup.withheld.isEmpty {
            HStack {
                Button(tr("Not Now")) { setup.openAddedInbox() }
                Button(tr("Grant Access")) { Task { await setup.startConsent(account: account) } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        } else {
            HStack {
                Button(tr("Add Another Account")) { Task { await setup.addAnother() } }
                Button(tr("Open Inbox")) { setup.openAddedInbox() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
    }

    private func folders(_ added: AddedPageData) -> some View {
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
    }

    /// What Google's page left unticked, and what Grant Access does.
    private func grant(_ added: AddedPageData) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(added.withheld, id: \.title) { feature in
                VStack(alignment: .leading) {
                    Text(feature.title)
                    Text(feature.covers).font(.caption).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
            Text(tr("Grant Access opens Google's page again. You can also do it later in Preferences."))
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }
}
