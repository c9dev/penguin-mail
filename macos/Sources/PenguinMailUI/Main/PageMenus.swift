import AppKit
import PenguinMailFFI
import PenguinMailModel

/// What a message window or the main window does for the menu of one
/// message: the mailbox the list shows, and the items it can run.
@MainActor
protocol MessageMenuHost: AnyObject {
    var menuMailbox: MailboxKey { get }
    func run(_ kind: MessageItemKind, on messageId: String, in key: ThreadKey) async
    func setFlag(_ color: FlagColorKind?, on messageId: String, in key: ThreadKey) async
    func runAction(_ name: String, on messageId: String, in key: ThreadKey) async
}

/// Builds the right-click menu for a request the page made. Rust lists the
/// items, their words and their order; this draws them and runs the ones
/// that need the window.
@MainActor
enum PageMenuBuilder {
    static func menu(
        for request: PageRequestData, conversation: Conversation, host: MessageMenuHost?
    ) async -> NSMenu? {
        switch request {
        case .link(let messageId, let href, _, _):
            if let link = conversation.linkMenu(href) { return linkMenu(link, conversation: conversation) }
            return await messageMenu(messageId, conversation: conversation, host: host)
        case .menu(let messageId, _, _):
            return await messageMenu(messageId, conversation: conversation, host: host)
        }
    }

    private static func linkMenu(_ link: LinkMenuData, conversation: Conversation) -> NSMenu {
        let menu = NSMenu(title: link.heading)
        menu.addItem(NSMenuItem.sectionHeader(title: link.heading))
        for item in link.items {
            let entry = ClosureItem(title: item.title) {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(item.value, forType: .string)
                if item.kind == .copyLinkWithoutTrackers { conversation.linkCopiedWithoutTrackers() }
            }
            menu.addItem(entry)
        }
        return menu
    }

    private static func messageMenu(
        _ messageId: String, conversation: Conversation, host: MessageMenuHost?
    ) async -> NSMenu? {
        guard let host, let key = conversation.key,
            let data = await conversation.messageMenu(messageId, in: host.menuMailbox)
        else { return nil }
        let menu = NSMenu(title: data.heading)
        menu.addItem(NSMenuItem.sectionHeader(title: data.heading))
        var first = true
        for group in data.groups {
            if group.isEmpty { continue }
            if !first { menu.addItem(.separator()) }
            first = false
            for item in group {
                if item.kind == .flagColor {
                    menu.addItem(flagColors(item.title, messageId: messageId, key: key, host: host))
                } else {
                    menu.addItem(
                        ClosureItem(title: item.title) {
                            if item.kind == .copyAddress, let address = data.address {
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString(address, forType: .string)
                            } else {
                                Task { await host.run(item.kind, on: messageId, in: key) }
                            }
                        })
                }
            }
        }
        if !data.actions.isEmpty {
            menu.addItem(.separator())
            for name in data.actions {
                menu.addItem(
                    ClosureItem(title: name) {
                        Task { await host.runAction(name, on: messageId, in: key) }
                    })
            }
        }
        return menu.items.count > 1 ? menu : nil
    }

    private static func flagColors(
        _ title: String, messageId: String, key: ThreadKey, host: MessageMenuHost
    ) -> NSMenuItem {
        let parent = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        let sub = NSMenu(title: title)
        for choice in FlagChoice.all {
            sub.addItem(
                ClosureItem(title: choice.name) {
                    Task { await host.setFlag(choice.kind, on: messageId, in: key) }
                })
        }
        sub.addItem(.separator())
        sub.addItem(
            ClosureItem(title: tr("Clear Flag")) {
                Task { await host.setFlag(nil, on: messageId, in: key) }
            })
        parent.submenu = sub
        return parent
    }
}

/// A menu item that runs a closure.
final class ClosureItem: NSMenuItem {
    private let run: () -> Void

    init(title: String, run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(fire), keyEquivalent: "")
        target = self
    }

    required init(coder: NSCoder) { fatalError("not from a nib") }

    @objc private func fire() { run() }
}

extension MainModel: MessageMenuHost {
    var menuMailbox: MailboxKey { mailbox ?? .unified(standard: .inbox) }

    func run(_ kind: MessageItemKind, on messageId: String, in key: ThreadKey) async {
        let one = ThreadKey(account: key.account, threadId: key.threadId, messageId: messageId)
        switch kind {
        case .reply: await respond(.reply, to: one)
        case .replyAll: await respond(.replyAll, to: one)
        case .forward: await respond(.forward, to: one)
        case .archive: await perform(.archive, on: one)
        case .trash: await perform(.trash, on: one)
        case .deleteForever: await perform(.deleteForever, on: one)
        case .markRead: await perform(.markRead, on: one)
        case .markUnread: await perform(.markUnread, on: one)
        case .flag, .unflag: await perform(.toggleFlag, on: one)
        case .label, .moveToFolder: await beginFiling(on: one)
        case .tags: await beginFiling(on: one, tags: true)
        case .export: await conversation.exportMessage(messageId)
        case .createRule: await createRule(of: one)
        // The menu itself draws the colors and copies the address.
        case .flagColor, .copyAddress: break
        }
    }

    func setFlag(_ color: FlagColorKind?, on messageId: String, in key: ThreadKey) async {
        let one = ThreadKey(account: key.account, threadId: key.threadId, messageId: messageId)
        await perform(color.map { .flagColor(color: $0) } ?? .clearFlag, on: one)
    }

    func runAction(_ name: String, on messageId: String, in key: ThreadKey) async {
        await runMessageAction(name, on: ThreadKey(account: key.account, threadId: key.threadId, messageId: messageId))
    }
}
