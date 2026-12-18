import Foundation

/// A paste of Markdown that went in as styled lines.
public struct PastedMarkdown: Equatable, Sendable {
    /// What was pasted, as the writer copied it.
    var text: String
    /// Where the styled lines are.
    var range: NSRange
    /// What those lines say, to see that they were not edited.
    var shown: String
}
