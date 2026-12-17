import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import Testing

@Test func aWordComesBackFromTheCatalogue() {
    #expect(!tr("Inbox").isEmpty)
}

@Test(.takesTurns) func theDemoCoreOpensAndCloses() throws {
    let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    mail.close()
}
