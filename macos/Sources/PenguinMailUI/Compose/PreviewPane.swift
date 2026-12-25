import PenguinMailModel
import SwiftUI
import WebKit

/// The message as it goes out, in a web view that runs no script and loads
/// nothing: Rust's preview page forbids both, and the view allows neither.
struct PreviewPane: NSViewRepresentable {
    let page: String

    func makeNSView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.defaultWebpagePreferences.allowsContentJavaScript = false
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.setAccessibilityLabel(tr("Preview"))
        view.navigationDelegate = context.coordinator
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        guard context.coordinator.shown != page else { return }
        context.coordinator.shown = page
        view.loadHTMLString(page, baseURL: nil)
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator: NSObject, WKNavigationDelegate {
        var shown = ""

        /// The page is the only thing the preview shows: a link in it goes
        /// nowhere from here.
        func webView(
            _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
            decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
        ) {
            decisionHandler(Self.allows(action.navigationType, action.request.url) ? .allow : .cancel)
        }

        /// Only the page this view hands WebKit loads, which has no address.
        /// A refresh in a quoted message goes somewhere with no click, and
        /// WebKit calls it the same kind of navigation.
        static func allows(_ kind: WKNavigationType, _ url: URL?) -> Bool {
            kind == .other && url?.absoluteString == "about:blank"
        }
    }
}
