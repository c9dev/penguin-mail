import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Contacts beside the sidebar, as Contacts.app lays it out: the lists and
/// accounts at the left, the people of the chosen list in the middle with a
/// search field, and the person at the right.
struct ContactsSpace: View {
    let model: MainModel
    @State private var searchShown = false
    @State private var visibility = NavigationSplitViewVisibility.all

    var body: some View {
        let contacts = model.contacts
        NavigationSplitView(columnVisibility: $visibility) {
            ContactsSidebar(model: model)
                .navigationSplitViewColumnWidth(min: 220, ideal: 230, max: 300)
        } content: {
            ContactList(model: contacts, palette: model.listLook?.palette ?? [])
                .navigationSplitViewColumnWidth(min: 260, ideal: 320, max: 460)
        } detail: {
            ContactDetail(model: contacts, palette: model.listLook?.palette ?? [])
        }
        .modifier(
            ContactSearch(
                visible: contacts.list?.searchVisible ?? true,
                text: Binding(get: { contacts.searchText }, set: { contacts.search($0) }),
                shown: $searchShown,
                prompt: contacts.list?.placeholder ?? tr("Search contacts")))
        // Command-F puts the cursor in the field.
        .onChange(of: contacts.searchRequested) { searchShown = true }
        .task { await contacts.open() }
    }
}

/// The search field at the trailing end of the toolbar, which Rust hides
/// while the list shows words instead of rows.
private struct ContactSearch: ViewModifier {
    let visible: Bool
    let text: Binding<String>
    let shown: Binding<Bool>
    let prompt: String

    func body(content: Content) -> some View {
        if visible {
            content.searchable(
                text: text, isPresented: shown, placement: .toolbar, prompt: Text(prompt))
        } else {
            content
        }
    }
}

/// The right column: the person's page, or nothing while none is chosen.
struct ContactDetail: View {
    let model: ContactsModel
    let palette: [String]

    var body: some View {
        Group {
            if case .person(let page) = model.page {
                PersonPage(page: page, model: model, palette: palette)
            } else {
                Color.clear
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
