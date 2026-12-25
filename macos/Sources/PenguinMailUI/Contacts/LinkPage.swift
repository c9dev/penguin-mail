import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Two contacts that look like one person: the two, whose name the person
/// shows under, what the page will say, and the link button.
struct LinkPage: View {
    let page: LinkPageData
    let model: ContactsModel
    let palette: [String]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(page.heading).font(.title2.weight(.semibold))
                Text(page.intro).foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 6) {
                    Text(page.twoTitle)
                        .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                        .accessibilityAddTraits(.isHeader)
                    ForEach(page.two, id: \.index) { contact in
                        VStack(alignment: .leading) {
                            Text(contact.name)
                            if !contact.sub.isEmpty {
                                Text(contact.sub).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                ChoicePicker(title: page.nameTitle, choices: page.names) { index in
                    Task { await model.showNameOf(first: index == 0) }
                }
                ContactCard(card: page.shows, model: model, palette: palette)
                Button(page.link) { Task { await model.link() } }
                    .buttonStyle(.borderedProminent).seasonFilled().controlSize(.large)
            }
            .padding(24)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }
}
