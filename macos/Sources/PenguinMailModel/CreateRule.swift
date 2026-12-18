import Foundation
import PenguinMailFFI

extension MainModel {
    /// Create Rule from one message, or the rows selected, or the
    /// conversation on screen when none is. Rust picks the message and says why there is none; the
    /// host opens the Rules sheet on it.
    public func createRule(of message: ThreadKey? = nil) async {
        var keys = message.map { [$0] } ?? rows.map(\.key).filter { selected.contains($0) }
        if keys.isEmpty, let key = conversation.key { keys = [key] }
        let answer: RuleFromData
        do {
            if let ruleFinder {
                answer = try await ruleFinder(keys)
            } else {
                answer = try await mail.ruleFrom(keys: keys)
            }
        } catch {
            return
        }
        guard !isClosed else { return }
        switch answer {
        case .open(let account, let message): showRuleFrom(account, message)
        case .refused(let line): say(line)
        }
    }
}
