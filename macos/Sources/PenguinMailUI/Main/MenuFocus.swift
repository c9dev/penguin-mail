import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The model the menu bar acts on, which the window in front publishes: the
/// main window's, or a message window's.
public struct MenuTargetKey: FocusedValueKey {
    public typealias Value = any MenuTarget
}

extension FocusedValues {
    public var menuTarget: (any MenuTarget)? {
        get { self[MenuTargetKey.self] }
        set { self[MenuTargetKey.self] = newValue }
    }
}

/// The key equivalent Rust gives a menu item, in SwiftUI's terms. Nil
/// when Rust gives none, or gives a key a menu cannot show.
public func keyboardShortcut(_ key: KeyEquivalentData?) -> KeyboardShortcut? {
    guard let key, let equivalent = keyEquivalent(key.key) else { return nil }
    var modifiers: EventModifiers = []
    if key.command { modifiers.insert(.command) }
    if key.shift { modifiers.insert(.shift) }
    if key.option { modifiers.insert(.option) }
    return KeyboardShortcut(equivalent, modifiers: modifiers)
}

/// A key's name as Rust gives it (a character, or GDK's name for a key with
/// none) as the key SwiftUI calls it.
func keyEquivalent(_ name: String) -> KeyEquivalent? {
    switch name {
    case "Delete", "BackSpace", "KP_Delete": return .delete
    case "Return", "KP_Enter": return .return
    case "Tab": return .tab
    case "space": return .space
    case "Escape": return .escape
    case "Left": return .leftArrow
    case "Right": return .rightArrow
    case "Up": return .upArrow
    case "Down": return .downArrow
    case "Home": return .home
    case "End": return .end
    case "Page_Up": return .pageUp
    case "Page_Down": return .pageDown
    default: break
    }
    // F1 to F20 are the private-use characters AppKit gives them.
    if name.hasPrefix("F"), let number = Int(name.dropFirst()), (1...20).contains(number),
        let scalar = Unicode.Scalar(0xF703 + number)
    {
        return KeyEquivalent(Character(scalar))
    }
    guard name.count == 1, let character = name.first else { return nil }
    return KeyEquivalent(character)
}
