import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The system's spell checker: the languages it has and what it calls them.
enum SpellingLanguages {
    static var installed: [String] {
        NSSpellChecker.shared.availableLanguages
    }

    /// "English (United States)" for "en_US", in the language the person
    /// reads.
    static func name(_ code: String) -> String {
        Locale.current.localizedString(forIdentifier: code) ?? code
    }

    /// The language a message is checked in when the account names none.
    static var system: String {
        name(Locale.preferredLanguages.first ?? "en")
    }
}

/// The Spelling group of the Writing pane: the language each account
/// checks in, and the words the writer kept.
struct SpellingGroup: View {
    let model: SettingsModel
    let spelling: SpellingData

    private var installed: [String] { SpellingLanguages.installed }

    var body: some View {
        Section {
            ForEach(spelling.accounts, id: \.id) { account in
                Picker(account.email, selection: choice(for: account)) {
                    Text(fill(tr("System: {language}"), ["language": SpellingLanguages.system]))
                        .tag([String]())
                    ForEach(options(for: account), id: \.self) { code in
                        Text(SpellingLanguages.name(code)).tag([code])
                    }
                    if installed.count > 1 {
                        Text(tr("All Installed Languages")).tag(installed)
                    }
                }
            }
        } header: {
            Text(tr("Spelling"))
        } footer: {
            Text(
                fill(
                    tr("The language each account checks spelling in. Dictionaries installed: {languages}."),
                    ["languages": installed.map(SpellingLanguages.name).formatted(.list(type: .and))]))
        }
        if !spelling.words.isEmpty {
            Section(tr("Words You Added")) {
                ForEach(spelling.words, id: \.self) { word in
                    HStack {
                        Text(word)
                        Spacer()
                        Button {
                            NSSpellChecker.shared.unlearnWord(word)
                            Task { await model.forgetWord(word) }
                        } label: {
                            Image(systemName: "minus.circle")
                        }
                        .buttonStyle(.borderless)
                        .help(fill(tr("Forget {word}"), ["word": word]))
                        .accessibilityLabel(fill(tr("Forget {word}"), ["word": word]))
                    }
                }
            }
        }
    }

    /// The installed languages, and one the account keeps that is no longer
    /// installed, so the picker can still show it.
    private func options(for account: SpellingAccountData) -> [String] {
        var codes = installed
        for code in account.languages where account.languages.count == 1 && !codes.contains(code) {
            codes.append(code)
        }
        return codes
    }

    private func choice(for account: SpellingAccountData) -> Binding<[String]> {
        Binding(
            get: { account.languages },
            set: { languages in
                Task { await model.setSpellLanguages(account: account.id, languages) }
            })
    }
}
