import Foundation
import PenguinMailFFI

extension MainModel {
    /// Reads the follow-up banner for the open mailbox again. Rust shows it
    /// over All Inboxes alone, while sent mail waits on a reply and until
    /// the person hides it. A read that comes after a newer one, or after
    /// the mailbox changed, is dropped.
    public func refreshFollowUpBanner() async {
        guard !isClosed, let shown = mailbox else { return }
        followUpTicket += 1
        let mine = followUpTicket
        let line = (try? await mail.followUpBanner(shown: shown)) ?? nil
        guard !isClosed, mine == followUpTicket, mailbox == shown else { return }
        if followUpBanner != line { followUpBanner = line }
    }

    /// Review: shows the Follow Up mailbox.
    public func reviewFollowUps() {
        select(mailbox: .followUp)
    }

    /// Hide Until Next Launch: Rust remembers it for this run.
    public func hideFollowUpBanner() {
        followUpBanner = nil
        followUpTicket += 1
        mail.hideFollowUpBanner()
    }
}
