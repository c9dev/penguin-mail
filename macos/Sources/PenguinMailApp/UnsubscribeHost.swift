import AppKit
import Foundation
import PenguinMailFFI
import WebKit

/// What the hidden view tells Rust, and what Rust is asked while a page
/// settles. `UnsubscribePage` is the real one; tests supply their own.
protocol UnsubscribeEvents: AnyObject, Sendable {
    func loadStarted()
    func loadFinished()
    func loadFailed(reason: String)
    func alerted(message: String)
    func scriptAnswered(token: UInt64, answer: String)
    func scriptFailed(token: UInt64, reason: String)
    func mayNavigate() async -> Bool
    func confirms() async -> Bool
}

extension UnsubscribePage: UnsubscribeEvents {}

/// The web view that reads an unsubscribe page out of sight, as Rust's run
/// drives it (`client::unsubscribe_page::hidden`). It is in no window and
/// keeps nothing: a data store of its own in memory, so the cookies a
/// newsletter's provider sets never meet the ones a message's remote
/// images set. Pictures are blocked, so a page cannot say it was opened by
/// fetching a tracking pixel. The page's own scripts run, since most of
/// these pages build their form with them, but pop-ups, downloads, dialogs
/// and permission requests are refused, and the page goes nowhere on its
/// own once it has settled. Rust's two scripts run in a content world of
/// their own, which the page's scripts cannot reach.
final class UnsubscribeWebHost: NSObject, UnsubscribeHost, @unchecked Sendable {
    private let viewer: Viewer
    private let lock = NSLock()
    private var address = ""
    private var told: UnsubscribeEvents?

    /// Who hears the view. Set once Rust has handed the object over.
    var events: UnsubscribeEvents? {
        get { lock.withLock { told } }
        set { lock.withLock { told = newValue } }
    }

    /// Where the view keeps what a page sets: nowhere on disk.
    @MainActor var isPersistent: Bool { viewer.isPersistent }

    /// How many views there have been, a new one for every run.
    @MainActor var views: Int { viewer.views }

    /// `filters` is where the compiled picture filter is kept.
    @MainActor init(filters: URL = UnsubscribeWebHost.defaultFilters) {
        viewer = Viewer(filters: filters)
        super.init()
        viewer.host = self
    }

    fileprivate func stand(on url: String) { lock.withLock { address = url } }

    // MARK: What Rust asks

    func load(url: String) {
        stand(on: url)
        Task { @MainActor in await viewer.load(url) }
    }

    func at() -> String { lock.withLock { address } }

    func run(token: UInt64, script: String) {
        Task { @MainActor in viewer.run(token, script) }
    }

    func reset() {
        Task { @MainActor in viewer.reset() }
    }

    /// Ends whatever the view is doing.
    func stop() {
        Task { @MainActor in viewer.stop() }
    }

    /// The cache folder the picture filter compiles into, as the GTK build
    /// keeps its own.
    static var defaultFilters: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Penguin Mail", isDirectory: true)
            .appendingPathComponent("content-filters", isDirectory: true)
    }

    /// The pictures a page may not fetch.
    static let blockImages =
        #"[{"trigger":{"url-filter":".*","resource-type":["image"]},"action":{"type":"block"}}]"#

    @MainActor
    fileprivate final class Viewer: NSObject, WKNavigationDelegate, WKUIDelegate {
        weak var host: UnsubscribeWebHost?
        private(set) var view: WKWebView
        private(set) var views = 1
        /// One for as long as the app runs. WebKit shares a named world between
        /// views, and crashed now and then when the last holder let it go.
        private static let world = WKContentWorld.world(name: "penguin-mail-unsubscribe")
        private var filter: WKContentRuleList?
        private let filters: URL

        var isPersistent: Bool { view.configuration.websiteDataStore.isPersistent }

        init(filters: URL) {
            self.filters = filters
            view = Viewer.makeView()
            super.init()
            view.navigationDelegate = self
            view.uiDelegate = self
        }

        /// A view with a data store of its own, kept in memory.
        private static func makeView() -> WKWebView {
            let config = WKWebViewConfiguration()
            config.websiteDataStore = .nonPersistent()
            config.preferences.javaScriptCanOpenWindowsAutomatically = false
            config.preferences.isElementFullscreenEnabled = false
            config.mediaTypesRequiringUserActionForPlayback = .all
            return WKWebView(frame: .zero, configuration: config)
        }

        /// A new view for the next run: what the last page set (cookies,
        /// cache, storage), its scripts and its timers go with the old one.
        func reset() {
            view.stopLoading()
            view.navigationDelegate = nil
            view.uiDelegate = nil
            view = Viewer.makeView()
            view.navigationDelegate = self
            view.uiDelegate = self
            views += 1
            host?.stand(on: "")
        }

        private var events: UnsubscribeEvents? { host?.events }

        func load(_ address: String) async {
            guard let target = URL(string: address) else {
                events?.loadFailed(reason: "not an address: \(address)")
                return
            }
            if filter == nil {
                try? FileManager.default.createDirectory(at: filters, withIntermediateDirectories: true)
                filter = try? await WKContentRuleListStore(url: filters).compileContentRuleList(
                    forIdentifier: "penguin-mail-unsubscribe-block-images",
                    encodedContentRuleList: UnsubscribeWebHost.blockImages)
            }
            guard let filter else {
                events?.loadFailed(reason: "the picture filter would not compile")
                return
            }
            let content = view.configuration.userContentController
            content.removeAllContentRuleLists()
            content.add(filter)
            if target.isFileURL {
                // A file may read its own folder and nothing beside it.
                view.loadFileURL(target, allowingReadAccessTo: target.deletingLastPathComponent())
            } else {
                view.load(URLRequest(url: target))
            }
        }

        func run(_ token: UInt64, _ script: String) {
            view.evaluateJavaScript(script, in: nil, in: Self.world) { [weak self] result in
                MainActor.assumeIsolated {
                    switch result {
                    case .success(let value):
                        let text: String =
                            switch value {
                            case let text as String: text
                            case let number as NSNumber: number.stringValue
                            default: ""
                            }
                        self?.events?.scriptAnswered(token: token, answer: text)
                    case .failure(let error):
                        self?.events?.scriptFailed(token: token, reason: error.localizedDescription)
                    }
                }
            }
        }

        func stop() {
            view.stopLoading()
        }

        // MARK: Navigation

        func webView(
            _ webView: WKWebView, decidePolicyFor action: WKNavigationAction
        ) async -> WKNavigationActionPolicy {
            // A page that wants a second window is a page that wants a
            // pop-up.
            if action.targetFrame == nil { return .cancel }
            return await events?.mayNavigate() == true ? .allow : .cancel
        }

        /// An answer WebKit cannot show is an answer it would put on the
        /// disk instead.
        func webView(
            _ webView: WKWebView, decidePolicyFor response: WKNavigationResponse
        ) async -> WKNavigationResponsePolicy {
            response.canShowMIMEType ? .allow : .cancel
        }

        func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
            events?.loadStarted()
        }

        func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
            if let url = webView.url { host?.stand(on: url.absoluteString) }
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            if let url = webView.url { host?.stand(on: url.absoluteString) }
            events?.loadFinished()
        }

        func webView(
            _ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
            withError error: Error
        ) {
            events?.loadFailed(reason: error.localizedDescription)
        }

        func webView(
            _ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error
        ) {
            events?.loadFailed(reason: error.localizedDescription)
        }

        // MARK: What nobody is there to answer

        func webView(
            _ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
            initiatedByFrame frame: WKFrameInfo
        ) async {
            events?.alerted(message: message)
        }

        func webView(
            _ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
            initiatedByFrame frame: WKFrameInfo
        ) async -> Bool {
            await events?.confirms() == true
        }

        func webView(
            _ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String,
            defaultText: String?, initiatedByFrame frame: WKFrameInfo
        ) async -> String? {
            nil
        }

        func webView(
            _ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin,
            initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType
        ) async -> WKPermissionDecision {
            .deny
        }
    }
}
