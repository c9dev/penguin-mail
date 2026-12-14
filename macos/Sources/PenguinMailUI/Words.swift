import PenguinMailFFI

/// `msgid` in the person's language, from the catalogue the Rust code reads.
/// Every word a view shows goes through here, so scripts/update-po.sh can
/// find it.
public func tr(_ msgid: String) -> String {
    PenguinMailFFI.tr(msgid: msgid)
}
