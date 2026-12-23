import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Someone who wrote to you and is in no contact: their face, the last
/// message, and where to save them. Saving is one account's choice, which
/// Rust lists.
struct FromMailPage: View {
    let page: FromPageData
    let model: ContactsModel
    let palette: [String]
    @State private var target: Int64?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                HStack(spacing: 16) {
                    ContactAvatar(face: page.face, palette: palette, size: 72)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(page.name).font(.title2.weight(.semibold)).textSelection(.enabled)
                        Text(page.sub).foregroundStyle(.secondary).textSelection(.enabled)
                        Button(tr("All Their Mail")) { model.searchMail(for: page.allMail) }
                    }
                }
                Text(page.hint).font(.callout).foregroundStyle(.secondary)
                save
                if let title = page.latestTitle, let latest = page.latest {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(title)
                            .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                            .accessibilityAddTraits(.isHeader)
                        PageLine(line: latest, model: model, writeFrom: page.targets.first?.account ?? 0)
                    }
                } else if page.mailPending {
                    ProgressView().controlSize(.small)
                }
                VStack(alignment: .leading, spacing: 8) {
                    Text(page.addressTitle)
                        .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                        .accessibilityAddTraits(.isHeader)
                    PageLine(line: page.address, model: model, writeFrom: page.targets.first?.account ?? 0)
                }
            }
            .padding(24)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }

    @ViewBuilder private var save: some View {
        if let none = page.noTargets {
            Text(none).font(.callout).foregroundStyle(.secondary)
        } else {
            VStack(alignment: .leading, spacing: 8) {
                Text(page.saveTo)
                    .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                    .accessibilityAddTraits(.isHeader)
                HStack {
                    Picker(
                        page.saveTo,
                        selection: Binding(
                            get: { target ?? page.targets.first?.account ?? 0 },
                            set: { target = $0 })
                    ) {
                        ForEach(page.targets, id: \.account) { chip in
                            Text(chip.full).tag(chip.account)
                        }
                    }
                    .labelsHidden().fixedSize()
                    Button(page.save) {
                        let account = target ?? page.targets.first?.account ?? 0
                        Task { await model.saveFromMail(to: account) }
                    }
                    .buttonStyle(.borderedProminent).seasonFilled()
                }
            }
        }
    }
}
