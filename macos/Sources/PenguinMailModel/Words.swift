import Foundation
import PenguinMailFFI

/// `msgid` in the person's language, from the catalogue the Rust code reads.
/// Every word a view shows goes through here, so scripts/update-po.sh can
/// find it.
public func tr(_ msgid: String) -> String {
    PenguinMailFFI.tr(msgid: msgid)
}

/// The `mailto:` address for a message to `address`. The address comes from
/// a message's From header, which anyone can write, so everything but plain
/// letters, digits and `@ + - . _ ~` is percent-encoded: a `?bcc=` or `&body=`
/// in it stays part of the address and adds no header to the new message.
public func mailtoURI(for address: String) -> String {
    let allowed = CharacterSet(
        charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789@+-._~")
    return "mailto:" + (address.addingPercentEncoding(withAllowedCharacters: allowed) ?? "")
}
