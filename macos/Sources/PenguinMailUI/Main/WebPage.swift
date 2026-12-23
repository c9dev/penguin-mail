import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import WebKit

/// The conversation's page. It keeps the rules the core states for it:
/// the page's own JavaScript is off, every navigation is cancelled and
/// handed to the app, `mailrs-cid:` pictures come from the core, and remote
/// loads stay blocked until the page says they are allowed.
struct WebPage: NSViewRepresentable {
    let page: PageState?
    let patch: PatchState?
    /// The picture the page asks for at a `mailrs-cid:` address.
    let picture: @MainActor (String) async throws -> InlinePicture
    /// A link to the web, for the system to open.
    let openLink: @MainActor (URL) -> Void
    /// A `mailto:` link, for a new message.
    let mailto: @MainActor (URL) -> Void
    /// A message header the person clicked, by message id.
    let toggle: @MainActor (String) -> Void
    /// The id of an attachment the person clicked.
    let saveAttachment: @MainActor (String) -> Void
    /// The id of a file whose preview the person asked for.
    var previewAttachment: @MainActor (String) -> Void = { _ in }
    /// The message whose files the person asked to save all at once.
    var saveAllAttachments: @MainActor (String) -> Void = { _ in }
    /// The message whose source the person asked to see.
    var viewSource: @MainActor (String) -> Void = { _ in }
    /// A read receipt the person answered: the message, and whether to send.
    var answerReceipt: @MainActor (String, Bool) -> Void = { _, _ in }
    /// A button of a booking or account card: its link.
    var cardAction: @MainActor (String) -> Void = { _ in }
    /// Where the find bar's engine goes.
    var find: FindModel?
    /// How much larger or smaller than normal the text draws.
    var zoom: Double = 1
    /// Where the page's print action goes.
    var printer: PagePrinter?
    /// The address of a sender whose face or name the person clicked.
    let openContact: @MainActor (String) -> Void
    /// The page could not take a patch: send it whole.
    let needsWhole: @MainActor () -> Void
    /// The scripts that ask for menus and show a hovered link, from Rust.
    var scripts: PageScriptsData?
    /// A menu the page asked for, built by the host; shown at the point.
    var menu: @MainActor (PageRequestData) async -> NSMenu? = { _ in nil }
    /// The preview of a link the pointer is on.
    var preview: @MainActor (String, String) -> LinkPreviewData? = { _, _ in nil }
    /// What a `mailrs:` address asks for.
    var request: @MainActor (String) -> PageRequestData? = { _ in nil }
    /// The page Rust sent finished loading.
    var loaded: @MainActor () -> Void = {}

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        // Nothing a page touches lands on disk.
        configuration.websiteDataStore = .nonPersistent()
        // The app's own scripts still run: evaluateJavaScript is not the
        // page's.
        configuration.defaultWebpagePreferences.allowsContentJavaScript = false
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        configuration.preferences.isElementFullscreenEnabled = false
        configuration.mediaTypesRequiringUserActionForPlayback = .all
        configuration.setURLSchemeHandler(context.coordinator.pictures, forURLScheme: Coordinator.pictureScheme)
        let view = PageView(frame: .zero, configuration: configuration)
        view.navigationDelegate = context.coordinator
        // A force click would fetch a link's page to preview it, and mail
        // never reaches the network on its own.
        view.allowsLinkPreview = false
        // Until the page draws, the color behind it is the window's.
        view.setValue(false, forKey: "drawsBackground")
        context.coordinator.view = view
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        let coordinator = context.coordinator
        coordinator.pictures.fetch = picture
        coordinator.openLink = openLink
        coordinator.mailto = mailto
        coordinator.toggle = toggle
        coordinator.saveAttachment = saveAttachment
        coordinator.previewAttachment = previewAttachment
        coordinator.saveAllAttachments = saveAllAttachments
        coordinator.viewSource = viewSource
        coordinator.answerReceipt = answerReceipt
        coordinator.cardAction = cardAction
        coordinator.install(find: find)
        view.pageZoom = zoom
        coordinator.install(printer: printer)
        coordinator.openContact = openContact
        coordinator.needsWhole = needsWhole
        coordinator.menu = menu
        coordinator.preview = preview
        coordinator.request = request
        coordinator.loaded = loaded
        coordinator.install(scripts)
        coordinator.show(page)
        coordinator.apply(patch)
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        static let pictureScheme = "mailrs-cid"

        let pictures = PictureHandler()
        weak var view: WKWebView?
        var openLink: @MainActor (URL) -> Void = { _ in }
        var mailto: @MainActor (URL) -> Void = { _ in }
        var toggle: @MainActor (String) -> Void = { _ in }
        var saveAttachment: @MainActor (String) -> Void = { _ in }
        var previewAttachment: @MainActor (String) -> Void = { _ in }
        var saveAllAttachments: @MainActor (String) -> Void = { _ in }
        var viewSource: @MainActor (String) -> Void = { _ in }
        var answerReceipt: @MainActor (String, Bool) -> Void = { _, _ in }
        var cardAction: @MainActor (String) -> Void = { _ in }
        var openContact: @MainActor (String) -> Void = { _ in }
        var needsWhole: @MainActor () -> Void = {}
        var menu: @MainActor (PageRequestData) async -> NSMenu? = { _ in nil }
        var preview: @MainActor (String, String) -> LinkPreviewData? = { _, _ in nil }
        var request: @MainActor (String) -> PageRequestData? = { _ in nil }
        var loaded: @MainActor () -> Void = {}
        private var installed = false
        private let hover = HoverHandler()

        /// Gives the find bar the web view's own search, and a count of the
        /// matches through the page, shadow trees and all.
        func install(find: FindModel?) {
            guard let find, let view else { return }
            find.use(
                FindEngine(
                    find: { [weak view] query, forward, caseSensitive in
                        guard let view else { return false }
                        let configuration = WKFindConfiguration()
                        configuration.backwards = !forward
                        configuration.caseSensitive = caseSensitive
                        configuration.wraps = true
                        return (try? await view.find(query, configuration: configuration))?.matchFound ?? false
                    },
                    count: { [weak view] query, caseSensitive in
                        guard let view else { return 0 }
                        let found = try? await view.callAsyncJavaScript(
                            Self.countScript, arguments: ["query": query, "caseSensitive": caseSensitive],
                            in: nil, contentWorld: .defaultClient)
                        return (found as? Int) ?? 0
                    },
                    clear: { [weak view] in
                        // An empty search takes the highlight away.
                        guard let view else { return }
                        Task { _ = try? await view.find("", configuration: WKFindConfiguration()) }
                    }))
        }

        /// Counts the text matches of a query in the page and in every open
        /// shadow tree, which is where a message's own body sits.
        static let countScript = #"""
            const needle = caseSensitive ? query : query.toLowerCase();
            let total = 0;
            const visit = (root) => {
              const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
              let node;
              while ((node = walker.nextNode())) {
                if (node.nodeType === Node.ELEMENT_NODE) {
                  if (node.shadowRoot) visit(node.shadowRoot);
                  continue;
                }
                const parent = node.parentElement;
                if (parent && ['SCRIPT', 'STYLE', 'NOSCRIPT'].includes(parent.tagName)) continue;
                const text = caseSensitive ? node.nodeValue : node.nodeValue.toLowerCase();
                let from = 0, at;
                while ((at = text.indexOf(needle, from)) !== -1) { total++; from = at + Math.max(needle.length, 1); }
              }
            };
            if (needle.length) visit(document.body);
            return total;
            """#

        /// Gives the model's printer the web view to print.
        func install(printer: PagePrinter?) {
            guard let printer, let view else { return }
            printer.action = { [weak view] in
                guard let view, let window = view.window else { return }
                let operation = view.printOperation(with: NSPrintInfo.shared)
                operation.view?.frame = view.bounds
                operation.runModal(for: window, delegate: nil, didRun: nil, contextInfo: nil)
            }
        }

        /// Puts Rust's menu and link-preview scripts into the page, once.
        func install(_ scripts: PageScriptsData?) {
            guard !installed, let scripts, let view else { return }
            installed = true
            let content = view.configuration.userContentController
            hover.coordinator = self
            content.add(hover, name: "mailrsLink")
            for source in [scripts.menu, scripts.linkPreview] {
                content.addUserScript(
                    WKUserScript(source: source, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
            }
        }

        /// The page said the pointer is on a link: answer with Rust's
        /// preview, which carries a warning when the link looks unsafe.
        fileprivate func hovered(_ body: String) {
            guard let data = body.data(using: .utf8),
                let message = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                let href = message["href"] as? String, let text = message["text"] as? String
            else { return }
            let link = preview(href, text)
            var reply: [String: Any] = ["load": message["load"] ?? "", "serial": message["serial"] ?? 0]
            if let link {
                reply["link"] = ["site": link.site, "address": link.address, "reason": link.reason]
            } else {
                reply["link"] = NSNull()
            }
            guard let out = try? JSONSerialization.data(withJSONObject: reply),
                let json = String(data: out, encoding: .utf8)
            else { return }
            view?.evaluateJavaScript("window.mailrsShowLinkPreview?.(\(json))", completionHandler: nil)
        }

        /// Pops the menu Rust's request asked for at the page's point.
        fileprivate func popUp(_ asked: PageRequestData) {
            let point: CGPoint
            switch asked {
            case .menu(_, let x, let y), .link(_, _, let x, let y): point = CGPoint(x: x, y: y)
            }
            Task { @MainActor in
                guard let menu = await self.menu(asked), let view = self.view else { return }
                menu.popUp(positioning: nil, at: point, in: view)
            }
        }

        private var shown: Int?
        private var parsed = false
        private var waiting: PatchState?
        private var patched = 0

        /// Loads `page` once, after the rule that blocks remote loads is
        /// compiled and in place.
        func show(_ page: PageState?) {
            guard page?.id != shown else { return }
            shown = page?.id
            parsed = false
            waiting = nil
            guard let page else {
                view?.loadHTMLString("", baseURL: nil)
                return
            }
            let id = page.id
            Task { @MainActor in
                let rules = page.blockRemote ? await RemoteBlock.rules() : nil
                // A later page took this one's place while the rules compiled.
                guard shown == id, let view else { return }
                let content = view.configuration.userContentController
                content.removeAllContentRuleLists()
                if let rules { content.add(rules) }
                view.loadHTMLString(page.html, baseURL: URL(string: page.baseURL))
            }
        }

        func apply(_ patch: PatchState?) {
            guard let patch, patch.id != patched else { return }
            patched = patch.id
            if parsed { run(patch) } else { waiting = patch }
        }

        /// Replaces each article by the `id` of its message, keeping the
        /// reader's place and which disclosures they opened. A page that
        /// cannot do it answers `whole`.
        private func run(_ patch: PatchState) {
            let pairs = patch.articles.map { [$0.messageId, $0.html] }
            guard let data = try? JSONSerialization.data(withJSONObject: pairs),
                let json = String(data: data, encoding: .utf8)
            else { return }
            let id = shown
            view?.evaluateJavaScript(Self.patchScript + "(" + json + ")") { [weak self] answer, error in
                MainActor.assumeIsolated {
                    guard let self, self.shown == id else { return }
                    if error != nil || (answer as? String) == "whole" { self.needsWhole() }
                }
            }
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            parsed = true
            if shown != nil { loaded() }
            if let waiting {
                self.waiting = nil
                run(waiting)
            }
        }

        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            crashed(at: .now)
        }

        private var redrawnAfterCrash: ContinuousClock.Instant?

        /// Draws the page again unless Rust says it is the page that ends
        /// the process, which then stays blank.
        func crashed(at now: ContinuousClock.Instant) {
            let since = redrawnAfterCrash.map { UInt64(max(0, ($0.duration(to: now)) / .milliseconds(1))) }
            guard pageRedrawsAfterCrash(parsed: parsed, since: since) else { return }
            redrawnAfterCrash = now
            needsWhole()
        }

        /// Lets the page's own `about:blank` load and refuses everything
        /// else, handing the address to the app.
        func webView(
            _ webView: WKWebView, decidePolicyFor action: WKNavigationAction
        ) async -> WKNavigationActionPolicy {
            let url = action.request.url
            let inFrame = action.targetFrame != nil
            if inFrame, url?.absoluteString == "about:blank" { return .allow }
            // Only a click by the reader on a link of the page itself acts.
            // Anything else the page or a message does to navigate is
            // refused without a word.
            guard action.navigationType == .linkActivated,
                action.targetFrame?.isMainFrame ?? true,
                let url
            else { return .cancel }
            follow(url)
            return .cancel
        }

        private func follow(_ url: URL) {
            switch url.scheme {
            case "http", "https":
                openLink(url)
            case "mailto":
                mailto(url)
            case "mailrs":
                let text = url.absoluteString
                if let id = text.stripping("mailrs:toggle/") {
                    toggle(id.removingPercentEncoding ?? id)
                } else if let id = text.stripping("mailrs:attachment/") {
                    // `{message id}/{index}`, the core's own id for the file.
                    saveAttachment(id.removingPercentEncoding ?? id)
                } else if let id = text.stripping("mailrs:preview/") {
                    previewAttachment(id.removingPercentEncoding ?? id)
                } else if let id = text.stripping("mailrs:receipt/send/") {
                    answerReceipt(id.removingPercentEncoding ?? id, true)
                } else if let id = text.stripping("mailrs:receipt/decline/") {
                    answerReceipt(id.removingPercentEncoding ?? id, false)
                } else if text.hasPrefix("mailrs:card/") {
                    cardAction(text)
                } else if let id = text.stripping("mailrs:source/") {
                    viewSource(id.removingPercentEncoding ?? id)
                } else if let id = text.stripping("mailrs:attachments/") {
                    saveAllAttachments(id.removingPercentEncoding ?? id)
                } else if let address = text.stripping("mailrs:contact/") {
                    openContact(address.removingPercentEncoding ?? address)
                } else if let asked = request(text) {
                    popUp(asked)
                }
            default:
                break
            }
        }

        static let patchScript = #"""
        (function (patches) {
          var holder = document.createElement('template');
          if (typeof holder.setHTMLUnsafe !== 'function') return 'whole';
          function keepDisclosures(before, after) {
            var oldDetails = before.querySelectorAll('details');
            var newDetails = after.querySelectorAll('details');
            for (var i = 0; i < Math.min(oldDetails.length, newDetails.length); i++) {
              newDetails[i].open = oldDetails[i].open;
            }
            var oldBodies = before.querySelectorAll('.body.html');
            var newBodies = after.querySelectorAll('.body.html');
            for (var i = 0; i < Math.min(oldBodies.length, newBodies.length); i++) {
              if (oldBodies[i].shadowRoot && newBodies[i].shadowRoot) {
                keepDisclosures(oldBodies[i].shadowRoot, newBodies[i].shadowRoot);
              }
            }
          }
          var anchor = null;
          var messages = document.querySelectorAll('article.message');
          for (var i = 0; i < messages.length; i++) {
            if (messages[i].getBoundingClientRect().bottom > 0) { anchor = messages[i].id; break; }
          }
          var before = anchor ? document.getElementById(anchor).getBoundingClientRect().top : 0;
          var missed = 0;
          patches.forEach(function (patch) {
            var old = document.getElementById('m-' + patch[0]);
            holder.setHTMLUnsafe(patch[1]);
            var fresh = holder.content.firstElementChild;
            if (old && fresh) {
              keepDisclosures(old, fresh);
              old.replaceWith(fresh);
            } else missed++;
          });
          if (anchor) {
            var now = document.getElementById(anchor);
            if (now) window.scrollBy(0, now.getBoundingClientRect().top - before);
          }
          return missed ? 'whole' : 'done';
        })
        """#
    }
}

private extension String {
    func stripping(_ prefix: String) -> String? {
        hasPrefix(prefix) ? String(dropFirst(prefix.count)) : nil
    }
}

/// The rules that block every remote load, compiled once for all pages.
@MainActor
private enum RemoteBlock {
    static let source = """
        [
          {"trigger": {"url-filter": "^https?:"}, "action": {"type": "block"}},
          {"trigger": {"url-filter": "^wss?:"}, "action": {"type": "block"}},
          {"trigger": {"url-filter": "^ftp:"}, "action": {"type": "block"}}
        ]
        """
    private static var compiled: WKContentRuleList?

    static func rules() async -> WKContentRuleList? {
        if let compiled { return compiled }
        let list = try? await WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: "block-remote", encodedContentRuleList: source)
        compiled = list
        return list
    }
}

/// Answers the page's requests at `mailrs-cid:` addresses from the core,
/// and ends the ones WebKit gave up on without answering them: WebKit
/// throws at an answer to a task it stopped.
@MainActor
final class PictureHandler: NSObject, WKURLSchemeHandler {
    var fetch: @MainActor (String) async throws -> InlinePicture = { _ in throw CancellationError() }
    private var live: Set<ObjectIdentifier> = []

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        let id = ObjectIdentifier(task as AnyObject)
        live.insert(id)
        guard let url = task.request.url else {
            live.remove(id)
            return task.didFailWithError(URLError(.badURL))
        }
        Task { @MainActor in
            do {
                let picture = try await fetch(url.absoluteString)
                guard live.remove(id) != nil else { return }
                let response = URLResponse(
                    url: url, mimeType: picture.mime,
                    expectedContentLength: picture.bytes.count, textEncodingName: nil)
                task.didReceive(response)
                task.didReceive(picture.bytes)
                task.didFinish()
            } catch {
                guard live.remove(id) != nil else { return }
                task.didFailWithError(URLError(.fileDoesNotExist))
            }
        }
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        live.remove(ObjectIdentifier(task as AnyObject))
    }
}

/// The page, trimmed of the items in WebKit's context menu that leave the
/// app or navigate: it keeps copying what is selected, a link or a picture.
final class PageView: WKWebView {
    private static let kept: Set<String> = [
        "WKMenuItemIdentifierCopy", "WKMenuItemIdentifierCopyLink", "WKMenuItemIdentifierCopyImage",
    ]

    override func willOpenMenu(_ menu: NSMenu, with event: NSEvent) {
        for item in menu.items.reversed()
        where !Self.kept.contains(item.identifier?.rawValue ?? "") {
            menu.removeItem(item)
        }
        super.willOpenMenu(menu, with: event)
    }
}

/// Receives the page's `mailrsLink` messages without keeping the
/// coordinator alive.
private final class HoverHandler: NSObject, WKScriptMessageHandler {
    weak var coordinator: WebPage.Coordinator?

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? String else { return }
        MainActor.assumeIsolated { coordinator?.hovered(body) }
    }
}
