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
        .safeAreaInset(edge: .top, spacing: 0) { ContactsBanner(model: contacts) }
        .modifier(
            ContactSearch(
                visible: contacts.list?.searchVisible ?? true,
                text: Binding(get: { contacts.searchText }, set: { contacts.search($0) }),
                shown: $searchShown,
                prompt: contacts.list?.placeholder ?? tr("Search contacts")))
        .toolbar {
            ToolbarItem {
                Button { contacts.beginNew() } label: {
                    Label(tr("New Contact"), systemImage: "plus")
                }
                .help(tr("New Contact"))
            }
        }
        // Rust's question before a move that would lose what the form holds.
        .alert(
            contacts.question?.heading ?? "",
            isPresented: Binding(get: { contacts.question != nil }, set: { _ in }),
            presenting: contacts.question
        ) { asked in
            Button(asked.keep, role: .cancel) { Task { await contacts.answer(discard: false) } }
            Button(asked.discard, role: .destructive) { Task { await contacts.answer(discard: true) } }
        } message: { asked in
            Text(asked.body)
        }
        // Command-F puts the cursor in the field.
        .onChange(of: contacts.searchRequested) { searchShown = true }
        .alert(
            contacts.turnOffAsk?.ask.heading ?? "",
            isPresented: Binding(
                get: { contacts.turnOffAsk != nil }, set: { if !$0 { contacts.cancelTurnOff() } }),
            presenting: contacts.turnOffAsk
        ) { asked in
            Button(asked.ask.cancel, role: .cancel) { contacts.cancelTurnOff() }
            Button(asked.ask.ok, role: .destructive) { Task { await contacts.confirmTurnOff() } }
        } message: { asked in
            Text(asked.ask.body)
        }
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

/// The right column: the page Rust drew for the row, or nothing while none
/// is chosen.
struct ContactDetail: View {
    let model: ContactsModel
    let palette: [String]

    var body: some View {
        Group {
            if !model.marked.isEmpty {
                ManyContacts(model: model)
            } else {
                switch model.page {
                case .person(let page): PersonPage(page: page, model: model, palette: palette)
                case .merge(let page): MergePage(page: page, model: model, palette: palette)
                case .link(let page): LinkPage(page: page, model: model, palette: palette)
                case .from(let page): FromMailPage(page: page, model: model, palette: palette)
                case .form:
                    if let form = model.form { ContactForm(form: form, model: model, palette: palette) }
                default: Color.clear
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// While several people are picked: how many, in Rust's words, and the
/// button that deletes them all.
struct ManyContacts: View {
    let model: ContactsModel

    var body: some View {
        let words = model.manyWords()
        VStack(spacing: 16) {
            Image(systemName: "person.2")
                .font(.system(size: 44)).foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(words.title).font(.title2)
            Button(words.delete, role: .destructive) { model.deleteSelection() }
                .controlSize(.large)
        }
        .accessibilityElement(children: .contain)
    }
}
