import PenguinMailFFI

/// Hears the demo core's events and does nothing with them.
public final class Deaf: EngineListener {
    public init() {}
    public func changed(event: EngineEvent) {}
}
