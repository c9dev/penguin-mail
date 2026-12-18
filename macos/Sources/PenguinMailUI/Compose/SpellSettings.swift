import AppKit
import PenguinMailFFI

/// How a message's spelling settings reach the system's spell checker.
enum SpellSettings {
    /// Sets the checker's language to the account's, and the words the writer
    /// kept as ignored in the message's document. No language follows the
    /// system's; several let the checker tell them apart.
    @MainActor static func apply(_ spelling: SpellingForData, tag: Int) {
        let checker = NSSpellChecker.shared
        switch spelling.languages.count {
        case 0:
            // Back to the system's own, which an earlier composer may have
            // left set to its account's language.
            checker.automaticallyIdentifiesLanguages = true
            if let system = checker.userPreferredLanguages.first { checker.setLanguage(system) }
        case 1:
            checker.automaticallyIdentifiesLanguages = false
            checker.setLanguage(spelling.languages[0])
        default:
            checker.automaticallyIdentifiesLanguages = true
            checker.setLanguage(spelling.languages[0])
        }
        checker.setIgnoredWords(spelling.words, inSpellDocumentWithTag: tag)
    }
}

extension NSString {
    /// The range of the word around `index`, or the character there for
    /// no word.
    func rangeOfWord(at index: Int) -> NSRange {
        var start = index
        var end = index
        while start > 0, isWordCharacter(at: start - 1) { start -= 1 }
        while end < length, isWordCharacter(at: end) { end += 1 }
        return NSRange(location: start, length: end - start)
    }

    private func isWordCharacter(at index: Int) -> Bool {
        let scalar = Unicode.Scalar(character(at: index))
        guard let scalar else { return false }
        return CharacterSet.letters.contains(scalar) || CharacterSet.decimalDigits.contains(scalar)
            || scalar == "'" || scalar == "’"
    }
}
