import Foundation
import PenguinMailModel
import PenguinMailUI

/// The composer windows that are open, so a quit can keep what each holds.
/// A window adds its model as it opens and removes it as it goes.
@MainActor
final class Composers {
    private struct Open {
        let model: ComposeModel
        let reveal: () -> Void
    }

    private var open: [ObjectIdentifier: Open] = [:]

    var count: Int { open.count }

    /// `reveal` brings the window forward, for the one that could not save.
    func add(_ model: ComposeModel, reveal: @escaping () -> Void) {
        open[ObjectIdentifier(model)] = Open(model: model, reveal: reveal)
    }

    func remove(_ model: ComposeModel) {
        open.removeValue(forKey: ObjectIdentifier(model))
    }

    /// Keeps what every open composer holds and closes the ones that did.
    /// False when some composer could not save: the app stays open, and
    /// the first of them comes forward saying why. Windows that do not
    /// answer within `patience` hold the quit no longer, as the GTK app's
    /// do not; that counts as saved.
    func saveAll(patience: Duration) async -> Bool {
        await Self.race(patience: patience) { await self.saveEach() } ?? true
    }

    private func saveEach() async -> Bool {
        var unkept: [Open] = []
        for entry in Array(open.values) {
            if await entry.model.flush() {
                entry.model.closeWindow()
            } else {
                unkept.append(entry)
            }
        }
        guard let first = unkept.first else { return true }
        first.reveal()
        return false
    }

    /// The answer of `work`, or nil when `patience` runs out first.
    static func race(
        patience: Duration, _ work: @escaping @MainActor @Sendable () async -> Bool
    ) async -> Bool? {
        await withTaskGroup(of: Bool?.self) { group in
            group.addTask { await work() }
            group.addTask {
                try? await Task.sleep(for: patience)
                return nil
            }
            var answer: Bool?
            if let first = await group.next() {
                answer = first
            }
            group.cancelAll()
            return answer
        }
    }
}
