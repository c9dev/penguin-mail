import Foundation
import PenguinMailFFI

extension Conversation {
    /// The scripts the page runs for its menus and its link preview.
    public func pageScripts() -> PageScriptsData { mail.pageScripts() }

    /// What a `mailrs:menu/` or `mailrs:link/` address asks for.
    public func pageRequest(_ uri: String) -> PageRequestData? { mail.pageRequest(uri: uri) }

    /// The menu of one message, as `mailbox` lists it. Nothing once the
    /// conversation left the screen or the message is gone.
    public func messageMenu(_ messageId: String, in mailbox: MailboxKey) async -> MessageMenuData? {
        guard let handle = currentHandle else { return nil }
        return (try? await handle.messageMenu(messageId: messageId, mailbox: mailbox)) ?? nil
    }

    /// The menu of a link in a message body, or nil for a link with none.
    public func linkMenu(_ href: String) -> LinkMenuData? { mail.linkMenu(href: href) }

    /// Counts a link copied without its tracking codes, for the Privacy page.
    public func linkCopiedWithoutTrackers() { mail.linkCopiedWithoutTrackers() }

    /// The address a click on `url` opens: without its trackers when the
    /// person asked for that.
    public func linkToOpen(_ url: URL) async -> URL {
        guard let text = try? await mail.openLink(href: url.absoluteString), let opened = URL(string: text)
        else { return url }
        return opened
    }

    /// What hovering `href`, shown as `text`, says.
    public func linkPreview(href: String, text: String) -> LinkPreviewData? {
        mail.linkPreview(href: href, text: text)
    }
}
