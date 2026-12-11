import Foundation

/// The dictionary's lines: terms to listen for, and "heard -> meant" corrections applied to transcripts.
struct Vocabulary: Sendable, Equatable {
    struct Correction: Sendable, Equatable {
        let heard: String
        let meant: String
    }

    private(set) var terms: [String] = []
    private(set) var corrections: [Correction] = []

    init(_ text: String) {
        for line in DictionaryText.terms(in: text) {
            guard let arrow = line.range(of: "->") ?? line.range(of: "→") else {
                add(line)
                continue
            }
            let heard = line[..<arrow.lowerBound].trimmingCharacters(in: .whitespaces)
            let meant = line[arrow.upperBound...].trimmingCharacters(in: .whitespaces)
            guard !heard.isEmpty, !meant.isEmpty else { continue }
            corrections.append(Correction(heard: heard, meant: meant))
            add(meant)
        }
    }

    private mutating func add(_ term: String) {
        if !terms.contains(where: { $0.caseInsensitiveCompare(term) == .orderedSame }) { terms.append(term) }
    }

    /// Replaces each heard word or phrase, whole words only, ignoring case.
    func apply(_ text: String) -> String {
        corrections.reduce(text) { text, correction in
            let pattern = #"(?<![\p{L}\p{N}])"# + NSRegularExpression.escapedPattern(for: correction.heard) + #"(?![\p{L}\p{N}])"#
            guard let regex = try? NSRegularExpression(pattern: pattern, options: .caseInsensitive) else { return text }
            return regex.stringByReplacingMatches(
                in: text, range: NSRange(text.startIndex..., in: text),
                withTemplate: NSRegularExpression.escapedTemplate(for: correction.meant))
        }
    }

    /// For Claude: the spellings to prefer, and what they were misheard as.
    var promptLine: String? {
        guard !terms.isEmpty else { return nil }
        let heard = corrections.map { "\"\($0.heard)\" → \($0.meant)" }
        return "Vocabulary: " + terms.joined(separator: ", ")
            + (heard.isEmpty ? "" : " (often misheard: " + heard.joined(separator: ", ") + ")")
    }
}
