import PenguinMailFFI
import PenguinMailUI
import Testing

/// Hears the demo core's events and does nothing with them.
final class Deaf: EngineListener {
    func changed(event: EngineEvent) {}
}

@Test func aWordComesBackFromTheCatalogue() {
    #expect(!tr("Inbox").isEmpty)
}

@Test func theDemoCoreOpensAndCloses() throws {
    let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    mail.close()
}
