import Foundation
import Testing
import WebKit

@testable import PenguinMailUI

/// What the composer's preview lets a page do.
@Suite(.serialized) @MainActor
struct PreviewPaneTests {
    @Test func onlyThePageItWasHandedLoads() {
        let page = URL(string: "about:blank")
        let web = URL(string: "https://refresh.example/")
        #expect(PreviewPane.Coordinator.allows(.other, page))
        #expect(!PreviewPane.Coordinator.allows(.other, web), "a refresh or a form a script sends")
        #expect(!PreviewPane.Coordinator.allows(.linkActivated, web))
        #expect(!PreviewPane.Coordinator.allows(.formSubmitted, web))
        #expect(!PreviewPane.Coordinator.allows(.other, nil))
    }

    @Test func theViewIsClosedAsAMessagePageIs() {
        let view = PreviewPane.view()
        #expect(view is PageView, "its menu cannot download a link")
        #expect(!view.allowsLinkPreview)
        #expect(!view.configuration.websiteDataStore.isPersistent)
        #expect(!view.configuration.defaultWebpagePreferences.allowsContentJavaScript)
    }

    /// The page itself loads, and the refresh in it, which WebKit asks about
    /// as it asks about the page, is refused.
    @Test func aRefreshInThePageIsRefused() async throws {
        let watching = Watching()
        let view = WKWebView(frame: .init(x: 0, y: 0, width: 200, height: 100))
        view.navigationDelegate = watching
        view.loadHTMLString(
            "<title>shown</title><meta http-equiv=refresh content='0;url=https://refresh.example/'>", baseURL: nil)
        let limit = ContinuousClock.now + .seconds(20)
        while watching.answers.count < 2, ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(watching.answers == ["about:blank allowed", "https://refresh.example/ refused"])
        #expect(view.title == "shown")
    }

    /// The preview's own delegate, with a note of what it answered.
    private final class Watching: NSObject, WKNavigationDelegate {
        let preview = PreviewPane.Coordinator()
        var answers: [String] = []

        func webView(
            _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
            decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
        ) {
            let url = action.request.url?.absoluteString ?? "nothing"
            preview.webView(webView, decidePolicyFor: action) { policy in
                self.answers.append("\(url) \(policy == .allow ? "allowed" : "refused")")
                decisionHandler(policy)
            }
        }
    }
}
