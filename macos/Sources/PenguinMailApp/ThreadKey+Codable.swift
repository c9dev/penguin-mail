import PenguinMailFFI

/// A conversation's window is named by its key, which SwiftUI saves and
/// hands back. UniFFI's record cannot synthesize this in another module.
extension ThreadKey: Codable {
    private enum Field: String, CodingKey {
        case account, threadId, messageId
    }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: Field.self)
        self.init(
            account: try fields.decode(Int64.self, forKey: .account),
            threadId: try fields.decode(String.self, forKey: .threadId),
            messageId: try fields.decodeIfPresent(String.self, forKey: .messageId))
    }

    public func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: Field.self)
        try fields.encode(account, forKey: .account)
        try fields.encode(threadId, forKey: .threadId)
        try fields.encodeIfPresent(messageId, forKey: .messageId)
    }
}
