import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Draws the items Rust gives for a sidebar row or an account heading, in
/// Rust's order, with a separator where it starts a new run. An item that
/// is off is left out: the account lacks what it opens. The caller says
/// what choosing one does.
struct MenuItems: View {
    let items: [MenuItemData]
    /// Items this window cannot do yet are left out.
    var skipping: Set<MenuItemKind> = []
    let choose: (MenuItemData, UInt32?) -> Void

    var body: some View {
        ForEach(Array(items.filter { $0.on && !skipping.contains($0.id) }.enumerated()), id: \.offset) {
            _, item in
            if item.separatorBefore { Divider() }
            if item.id == .color {
                Menu(item.title) {
                    ForEach(item.choices, id: \.index) { choice in
                        Button(choice.title) { choose(item, choice.index) }
                    }
                }
            } else {
                Button(item.title, role: item.destructive ? .destructive : nil) { choose(item, nil) }
            }
        }
    }
}

/// A row's own menu, asked for when the row appears and again when the
/// sidebar changes.
struct RowMenuModifier: ViewModifier {
    let model: MainModel
    let key: MailboxKey

    func body(content: Content) -> some View {
        content
            .contextMenu {
                if let items = model.menus.rows[key], !items.isEmpty {
                    MenuItems(items: items) { item, color in
                        Task {
                            if let color { await model.menus.choose(color: color, label: key) } else { await model.menus.choose(item, row: key) }
                        }
                    }
                }
            }
            .task(id: model.sidebar) { await model.menus.load(row: key) }
    }
}

/// The alerts the menus raise: the question before emptying a Trash, and the
/// messages that will not download.
struct SidebarMenuAlerts: ViewModifier {
    let model: MainModel

    func body(content: Content) -> some View {
        content
            .alert(
                model.menus.emptying?.question.heading ?? "",
                isPresented: Binding(get: { model.menus.emptying != nil }, set: { _ in }),
                presenting: model.menus.emptying
            ) { asked in
                // Cancel is the default: the yes erases for good.
                Button(tr("Cancel"), role: .cancel) { Task { await model.menus.answer(emptying: false) } }
                Button(asked.question.verb, role: .destructive) {
                    Task { await model.menus.answer(emptying: true) }
                }
            } message: { asked in
                Text(asked.question.body)
            }
            .alert(
                model.menus.deletingSmart?.question.heading ?? "",
                isPresented: Binding(get: { model.menus.deletingSmart != nil }, set: { _ in }),
                presenting: model.menus.deletingSmart
            ) { asked in
                Button(tr("Cancel"), role: .cancel) { model.menus.answer(deletingSmart: false) }
                Button(asked.question.verb, role: .destructive) { model.menus.answer(deletingSmart: true) }
            } message: { asked in
                Text(asked.question.body)
            }
            .alert(
                model.menus.failing?.heading ?? "",
                isPresented: Binding(get: { model.menus.failing != nil }, set: { _ in }),
                presenting: model.menus.failing
            ) { _ in
                Button(tr("Close")) { model.menus.dismissFailing() }
            } message: { found in
                Text(([found.body] + found.lines).joined(separator: "\n\n"))
            }
    }
}
