import Foundation
import PenguinMailFFI

extension MainModel {
    /// Reads the storage bands for the open mailbox again. Rust shows one
    /// over All Inboxes and over its account's own mailboxes, never over a
    /// search, and not for a level the person closed. A read that comes
    /// after a newer one, or after the mailbox changed, is dropped.
    public func refreshStorageBands() async {
        guard !isClosed, let shown = mailbox else { return }
        bandTicket += 1
        let mine = bandTicket
        let answer: [StorageBandData]
        if let bandReader {
            answer = await bandReader(shown)
        } else {
            answer = (try? await mail.storageBands(shown: shown)) ?? []
        }
        guard !isClosed, mine == bandTicket, mailbox == shown else { return }
        storageBands = answer
    }

    /// Review Storage: Rust keeps the dismissal at the level the account is
    /// at, and Settings opens on the account, where its space shows.
    public func reviewStorage(_ band: StorageBandData) {
        storageBands.removeAll { $0.account == band.account }
        Task {
            try? await mail.reviewStorage(account: band.account)
            await refreshStorageBands()
        }
        showAccount(band.account)
    }

    /// The band's close button: it stays down until the next launch or the
    /// account's next level.
    public func hideStorageBand(_ band: StorageBandData) {
        storageBands.removeAll { $0.account == band.account }
        mail.hideStorageBand(account: band.account)
    }
}
