import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One Write with AI review: the instruction, the suggestion and what
/// applying it replaces. Rust says what the menu holds, which part of the
/// body is held, what the model is asked and what each state says; this
/// holds the answers for the sheet, as the GTK composer's dialog does.
@MainActor @Observable
public final class WritingReviewModel: Identifiable {
    public let id = UUID()
    let item: WritingItem
    let disclosure: String
    let words: WritingReview
    /// The words the suggestion replaces, where they were, and the edit
    /// count when they were held.
    let held: NSRange
    let heldText: String
    let revision: Int
    public var request: String
    public var suggestion = ""
    public var status = ""
    public private(set) var generating = false
    private var stop: WritingStop?

    init(item: WritingItem, review: WritingReview, held: NSRange, heldText: String, revision: Int) {
        self.item = item
        disclosure = review.disclosure
        words = review
        self.held = held
        self.heldText = heldText
        self.revision = revision
        request = item.request
    }

    var canApply: Bool { !generating && !suggestion.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    func generate(in model: ComposeModel) async {
        guard !generating, !request.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        let stop = WritingStop()
        self.stop = stop
        generating = true
        status = words.generating
        defer {
            generating = false
            self.stop = nil
        }
        do {
            let answer = try await model.mail.suggestWriting(
                draft: model.draftData(), key: item.key, request: request, text: heldText, stop: stop)
            if answer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                status = words.nothing
            } else {
                suggestion = answer
                status = words.ready
            }
        } catch {
            status = ComposeModel.words(error)
        }
    }

    func stopGenerating() { stop?.stop() }
}

extension ComposeModel {
    /// Reads the Write with AI menu for this composer.
    func readWritingMenu() async {
        writingMenu = try? await mail.writingMenu(draft: draftData())
    }

    /// Opens the review for `item` on the selected words, or on the
    /// writer's words above the signature and the quote.
    func openWriting(_ item: WritingItem) async {
        guard phase == .editing, locked == nil, writingReview == nil else { return }
        do {
            let review = try await mail.writingReview(key: item.key)
            let held: NSRange
            if body.selection.length > 0 {
                held = body.selection
            } else {
                let lines = Int(try await mail.writingLines(draft: draftData()))
                let starts = body.lineStarts()
                let end = lines < starts.count ? starts[lines] : body.storage.length
                held = NSRange(location: 0, length: end)
            }
            let text = (body.storage.string as NSString).substring(with: held)
            if let problem = writingHeldProblem(text: text) {
                notice = problem
                return
            }
            writingReview = WritingReviewModel(
                item: item, review: review, held: held, heldText: text, revision: editCount)
        } catch {
            notice = Self.words(error)
        }
    }

    /// Puts the reviewed suggestion in place of the held words, in one
    /// step Undo takes back, while they are still as they were. Their
    /// formatting goes, as in the GTK composer. Gives the reason when it
    /// cannot.
    func applyWriting(_ review: WritingReviewModel) -> String? {
        let storage = body.storage
        let unchanged =
            editCount == review.revision && NSMaxRange(review.held) <= storage.length
            && (storage.string as NSString).substring(with: review.held) == review.heldText
        if let problem = writingApplyProblem(text: review.suggestion, unchanged: unchanged) {
            return problem
        }
        // The held words' trailing blank lines stay, so the signature or the
        // quote keeps its distance; an empty part above the signature gets one.
        var suffix = String(review.heldText.reversed().prefix { $0 == "\n" })
        if review.held.location == 0, review.held.length == 0, storage.length > 0 { suffix = "\n\n" }
        var text = review.suggestion
        while text.last?.isWhitespace == true { text.removeLast() }
        let style = body.isMarkdown ? BodyStyle.source : BodyStyle.typing
        body.replace(review.held, with: NSAttributedString(string: text + suffix, attributes: style))
        writingReview = nil
        return nil
    }
}

/// The sparkle menu at the start of the composer's toolbar. It shows only
/// while a model is set up for the assistant.
struct WritingMenuButton: View {
    @Bindable var model: ComposeModel

    var body: some View {
        if let menu = model.writingMenu, menu.offered {
            Menu {
                ForEach(menu.items, id: \.key) { item in
                    Button(item.label) { Task { await model.openWriting(item) } }
                }
            } label: {
                Label(menu.title, systemImage: "sparkles")
            }
            .disabled(model.phase != .editing || model.locked != nil)
            .help(menu.title)
            .accessibilityLabel(menu.title)
        }
    }
}

/// The review: the instruction to change, Generate and Stop, the
/// suggestion to edit, and Apply to Draft.
struct WritingSheet: View {
    let model: ComposeModel
    @Bindable var review: WritingReviewModel
    @State private var problem: String?

    var body: some View {
        page.frame(minWidth: 560, idealWidth: 640, minHeight: 520, idealHeight: 600)
    }

    /// What the sheet holds, at the height it needs.
    var page: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(model.writingMenu?.title ?? "").font(.headline)
            Text(review.disclosure).font(.callout).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            TextEditor(text: $review.request)
                .font(.body)
                // One height: a box that could also grow took the room the
                // suggestion needs, and pushed the buttons off the sheet.
                .frame(height: 80)
                .border(.separator)
                .accessibilityLabel(tr("Writing Instructions"))
            HStack {
                Button {
                    Task { await review.generate(in: model) }
                } label: {
                    Label(tr("Generate Suggestion"), systemImage: "sparkles")
                }
                .disabled(review.generating)
                Button {
                    review.stopGenerating()
                } label: {
                    Label(tr("Stop"), systemImage: "stop.fill")
                }
                .disabled(!review.generating)
                if review.generating { ProgressView().controlSize(.small) }
                Spacer()
            }
            Text(problem ?? review.status).font(.callout).foregroundStyle(problem == nil ? .secondary : Color.red)
                .fixedSize(horizontal: false, vertical: true)
            TextEditor(text: $review.suggestion)
                .font(.body)
                .frame(minHeight: 120)
                .border(.separator)
                .disabled(review.generating)
                .accessibilityLabel(tr("Suggested Text"))
            HStack {
                Spacer()
                Button(tr("Cancel"), role: .cancel) {
                    review.stopGenerating()
                    model.writingReview = nil
                }
                .keyboardShortcut(.cancelAction)
                Button(tr("Apply to Draft")) {
                    problem = model.applyWriting(review)
                }
                .keyboardShortcut(.defaultAction)
                .disabled(!review.canApply)
            }
        }
        .padding(20)
    }
}
