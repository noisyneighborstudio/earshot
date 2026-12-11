import ApplicationServices
import Foundation

/// A copy of part of an Accessibility tree, so caption parsing is plain logic.
struct AXNode: Equatable, Sendable {
    var role = ""
    var text = ""
    var children: [AXNode] = []

    /// Static text in reading order.
    var texts: [String] {
        let own = role == "AXStaticText" && !text.trimmingCharacters(in: .whitespaces).isEmpty ? [text] : []
        return own + children.flatMap(\.texts)
    }
}

/// One caption bubble: who spoke and what they said.
struct CaptionBlock: Equatable, Sendable {
    let name: String
    let text: String
}

/// Live captions in browser calls (Google Meet). Each turn is the speaker's name, then their words. Matched by shape, not by label, so it works in any UI language.
enum CallCaptions {
    /// The blocks in a landmark region, or nil when the region isn't shaped like captions.
    static func blocks(in region: AXNode) -> [CaptionBlock]? {
        var container = region
        while container.children.count == 1 { container = container.children[0] }
        // Chrome nests each turn in one group; Safari lists name and words as flat siblings.
        let groups = container.children.map(\.texts).filter { !$0.isEmpty }
        let turns = groups.allSatisfy { $0.count == 1 }
            ? stride(from: 0, to: groups.count - 1, by: 2).map { groups[$0] + groups[$0 + 1] }
            : groups
        let blocks = turns.compactMap { texts -> CaptionBlock? in
            guard texts.count >= 2, let name = SpeakerMarkers.clean(texts[0]),
                  name.split(separator: " ").count <= 5 else { return nil }
            return CaptionBlock(name: name, text: texts.dropFirst().joined(separator: " "))
        }
        return blocks.isEmpty ? nil : blocks
    }
}

extension CallCaptions {
    /// Meet's captions button. Its label is localized ("Turn on captions"); its icon ligature isn't,
    /// when the browser exposes it.
    static func isCaptionsToggle(_ node: AXNode, description: String) -> Bool {
        description.localizedCaseInsensitiveContains("caption") || node.texts.contains { captionIcons.contains($0) }
    }

    private static let captionIcons: Set<String> = ["closed_caption", "closed_caption_off", "translate_cc"]
}

/// Turns successive caption reads into "who is talking now": whoever's newest caption just grew.
struct CaptionTracker: Sendable {
    private var last: [CaptionBlock] = []

    /// Meet labels the user's own captions "You"; the mic already covers them.
    static let selfLabels: Set<String> = ["You"]

    mutating func talking(_ blocks: [CaptionBlock]) -> [String] {
        // Only the newest blocks: Meet also edits older ones to fix words, which isn't speech.
        let changed = blocks.suffix(2).filter { !last.contains($0) }.map(\.name)
        last = blocks
        var seen = Set<String>()
        return changed.filter { !Self.selfLabels.contains($0) && seen.insert($0).inserted }
    }
}

extension AXNode {
    /// Copies `element`'s subtree, bounded so a huge page can't stall polling.
    static func snapshot(_ element: AXUIElement, depth: Int = 10, budget: inout Int) -> AXNode {
        budget -= 1
        var node = AXNode(role: AX.attribute(element, kAXRoleAttribute) as? String ?? "")
        node.text = AX.attribute(element, kAXValueAttribute) as? String ?? AX.attribute(element, kAXTitleAttribute) as? String ?? ""
        guard depth > 0 else { return node }
        for child in AX.children(element) where budget > 0 {
            node.children.append(snapshot(child, depth: depth - 1, budget: &budget))
        }
        return node
    }
}
