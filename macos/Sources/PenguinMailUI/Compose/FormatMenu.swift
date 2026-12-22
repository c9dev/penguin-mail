import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What the Format menu and the composer's toolbar can do to the body.
public enum FormatCommand: CaseIterable, Sendable, Hashable {
    case bold, italic, strikethrough, code, link, describePicture
    case paragraph, heading1, heading2, heading3, codeBlock
    case bulletedList, numberedList
    case increaseQuote, decreaseQuote, removeQuotedText
    case clear
    case writeInMarkdown, turnMarkdownIntoFormatting
    case sendAsPlainText

    public var title: String {
        switch self {
        case .writeInMarkdown: tr("Write in Markdown")
        case .turnMarkdownIntoFormatting: tr("Turn Markdown into Formatting")
        case .sendAsPlainText: tr("Send as Plain Text")
        case .bold: tr("Bold")
        case .italic: tr("Italic")
        case .strikethrough: tr("Strikethrough")
        case .code: tr("Code")
        case .link: tr("Add Link")
        case .describePicture: tr("Describe Picture…")
        case .paragraph: tr("Paragraph")
        case .heading1: tr("Heading 1")
        case .heading2: tr("Heading 2")
        case .heading3: tr("Heading 3")
        case .codeBlock: tr("Code Block")
        case .bulletedList: tr("Bulleted List")
        case .numberedList: tr("Numbered List")
        case .increaseQuote: tr("Increase Quote Level")
        case .decreaseQuote: tr("Decrease Quote Level")
        case .removeQuotedText: tr("Remove Quoted Text")
        case .clear: tr("Clear Formatting")
        }
    }

    /// The paragraph style a command names, if it names one.
    var paragraph: BodyKind? {
        switch self {
        case .paragraph: .paragraph
        case .heading1: .heading(level: 1)
        case .heading2: .heading(level: 2)
        case .heading3: .heading(level: 3)
        case .codeBlock: .code
        default: nil
        }
    }

    var shortcut: KeyboardShortcut? {
        switch self {
        case .bold: KeyboardShortcut("b")
        case .italic: KeyboardShortcut("i")
        case .strikethrough: KeyboardShortcut("x", modifiers: [.command, .shift])
        case .link: KeyboardShortcut("k")
        case .bulletedList: KeyboardShortcut("8", modifiers: [.command, .shift])
        case .numberedList: KeyboardShortcut("7", modifiers: [.command, .shift])
        case .increaseQuote: KeyboardShortcut("'")
        case .decreaseQuote: KeyboardShortcut("'", modifiers: [.command, .option])
        default: nil
        }
    }
}

extension ComposeModel {
    /// Does what a Format command says to the words the selection holds.
    public func run(_ command: FormatCommand) {
        if let kind = command.paragraph { return setStyle(kind) }
        switch command {
        case .bold: toggle(.bold)
        case .italic: toggle(.italic)
        case .strikethrough: toggle(.strike)
        case .code: toggle(.code)
        case .link: linkRequested = true
        case .describePicture: beginDescribing()
        case .bulletedList: toggle(list: .bullets)
        case .numberedList: toggle(list: .numbers)
        case .increaseQuote: quote(by: 1)
        case .decreaseQuote: quote(by: -1)
        case .removeQuotedText: removeQuotedText()
        case .clear: clearFormatting()
        case .writeInMarkdown: Task { await switchFormat(to: .markdown) }
        case .turnMarkdownIntoFormatting: Task { await formatMarkdown() }
        case .sendAsPlainText: setPlainOnly(!plainOnly)
        default: break
        }
    }

    /// Whether a command's mark shows: the style the cursor is in.
    public func isOn(_ command: FormatCommand) -> Bool {
        _ = bodyState
        if let kind = command.paragraph { return body.paragraphKind == kind }
        switch command {
        case .bold: return isActive(.bold)
        case .italic: return isActive(.italic)
        case .strikethrough: return isActive(.strike)
        case .code: return isActive(.code)
        case .bulletedList: return body.paragraphKind == .bullet
        case .numberedList: return body.paragraphKind == .numbered
        case .writeInMarkdown: return format == .markdown
        case .sendAsPlainText: return plainOnly
        default: return false
        }
    }

    /// Whether the body can take a command now: the message is still being
    /// written.
    public var canFormat: Bool { phase == .editing && format == .rich }

    /// Whether a command applies now. The two that change how the message is
    /// written do in either way of writing.
    public func canRun(_ command: FormatCommand) -> Bool {
        switch command {
        case .writeInMarkdown: phase == .editing && format == .rich
        case .turnMarkdownIntoFormatting, .sendAsPlainText: phase == .editing
        case .describePicture: canDescribePicture
        // In Markdown too: the quote is lines that start with ">".
        case .removeQuotedText: phase == .editing && locked == nil && hasQuote
        default: canFormat
        }
    }
}

/// The model the Format menu acts on, which the composer window in front
/// publishes.
public struct ComposeModelKey: FocusedValueKey {
    public typealias Value = ComposeModel
}

extension FocusedValues {
    public var composeModel: ComposeModel? {
        get { self[ComposeModelKey.self] }
        set { self[ComposeModelKey.self] = newValue }
    }
}

/// The Format menu's items, for the menu bar and the toolbar. With no
/// composer in front they are there and off.
public struct FormatItems: View {
    let model: ComposeModel?

    public init(model: ComposeModel?) {
        self.model = model
    }

    public var body: some View {
        item(.bold)
        item(.italic)
        item(.strikethrough)
        item(.code)
        item(.link)
        item(.describePicture)
        Divider()
        Menu(tr("Paragraph Style")) {
            ForEach([FormatCommand.paragraph, .heading1, .heading2, .heading3, .codeBlock], id: \.self) {
                item($0)
            }
        }
        .disabled(!(model?.canFormat ?? false))
        item(.bulletedList)
        item(.numberedList)
        item(.increaseQuote)
        item(.decreaseQuote)
        item(.removeQuotedText)
        Divider()
        item(.clear)
        Divider()
        item(.turnMarkdownIntoFormatting)
        item(.writeInMarkdown)
        Divider()
        item(.sendAsPlainText)
    }

    @ViewBuilder private func item(_ command: FormatCommand) -> some View {
        Toggle(
            command.title,
            isOn: Binding(
                get: { model?.isOn(command) ?? false },
                set: { _ in model?.run(command) })
        )
        .optionalShortcut(command.shortcut)
        .disabled(!(model?.canRun(command) ?? false))
    }
}

extension View {
    @ViewBuilder fileprivate func optionalShortcut(_ shortcut: KeyboardShortcut?) -> some View {
        if let shortcut { keyboardShortcut(shortcut) } else { self }
    }
}
