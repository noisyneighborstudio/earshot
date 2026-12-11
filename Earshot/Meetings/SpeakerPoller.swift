import AppKit
import ApplicationServices
import os

/// While recording, samples the call app's Accessibility tree for "who is talking" labels, and in
/// browser calls the live captions, building a timeline used to put names on the "Others"
/// transcript. Runs off the main thread.
final class SpeakerPoller: Sendable {
    private struct State {
        var timeline: [SpeakerSample] = []
        var participants: Set<String> = []
        var captions = CaptionTracker()
    }

    /// What one pass over the call windows found.
    private struct Read {
        var labels: [String] = []
        var captions: [CaptionBlock] = []
        /// Toggle buttons in browser calls; one may switch captions on.
        var toggles: [AXUIElement] = []
    }

    private let state = OSAllocatedUnfairLock(initialState: State())
    private let loop: Task<Void, Never>
    private let startedAt: ContinuousClock.Instant

    private static let interval: Duration = .milliseconds(500)
    private static let nodeBudget = 4000
    private static let maxDepth = 40
    private static let maxCaptionPresses = 5
    private static let log = Logger(subsystem: "studio.noisyneighbor.earshot", category: "speakers")

    /// `pids` are the call app's main processes; for browsers only call-looking windows are read.
    init(pids: [pid_t], platform: MeetingPlatform, startedAt: ContinuousClock.Instant, enableCaptions: Bool) {
        let markers = SpeakerMarkers.forPlatform(platform)
        let state = self.state
        self.startedAt = startedAt
        loop = Task.detached(priority: .utility) {
            #if DEBUG
            var dumped = false
            #endif
            var captionPresses = enableCaptions && platform.isBrowser ? 0 : Self.maxCaptionPresses
            var nextPress: TimeInterval = 0
            while !Task.isCancelled {
                let read = Self.read(pids: pids, browser: platform.isBrowser, markers: markers)
                let time = startedAt.duration(to: .now).seconds
                if captionPresses < Self.maxCaptionPresses, time >= nextPress {
                    switch read.captions.isEmpty ? Self.captionsToggle(in: read.toggles) : nil {
                    case (let button, false)?:
                        // The call page may ignore a press while it loads, so try again a few times.
                        AXUIElementPerformAction(button, kAXPressAction as CFString)
                        captionPresses += 1
                        nextPress = time + 3
                        Self.log.info("turned on call captions (attempt \(captionPresses))")
                    case (_, true)?:
                        // On, by us or the user. Stop for good so turning them off sticks.
                        captionPresses = Self.maxCaptionPresses
                    case nil:
                        if !read.captions.isEmpty { captionPresses = Self.maxCaptionPresses }
                    }
                }
                let (labels, captions) = (read.labels, read.captions)
                state.withLock {
                    var seen = Set<String>()
                    let names = (labels + $0.captions.talking(captions)).filter { seen.insert($0).inserted }
                    // Anyone captioned was in the call, even when the read missed the moment they spoke.
                    $0.participants.formUnion(captions.map(\.name).filter { !CaptionTracker.selfLabels.contains($0) })
                    guard !names.isEmpty else { return }
                    $0.timeline.append(SpeakerSample(time: time, names: names))
                    $0.participants.formUnion(names)
                }
                #if DEBUG
                if platform.isBrowser, !dumped, time > 30 {
                    dumped = true
                    Self.dumpTree(pids: pids)
                }
                #endif
                try? await Task.sleep(for: Self.interval)
            }
        }
    }

    var timeline: [SpeakerSample] { state.withLock { $0.timeline } }
    var participants: [String] { state.withLock { $0.participants.sorted() } }

    /// Names shown as talking within the last second or so.
    var speakingNow: [String] {
        let now = startedAt.duration(to: .now).seconds
        return state.withLock { s in
            guard let last = s.timeline.last, now - last.time < 1.25 else { return [] }
            return last.names
        }
    }

    func stop() { loop.cancel() }

    private static func read(pids: [pid_t], browser: Bool, markers: SpeakerMarkers) -> Read {
        var read = Read()
        for window in callWindows(pids: pids, browser: browser) {
            var regions: [AXUIElement] = []
            walk(window, markers: markers, labels: &read.labels, regions: &regions, toggles: &read.toggles, findRegions: browser)
            for region in regions {
                var budget = 600
                if let blocks = CallCaptions.blocks(in: AXNode.snapshot(region, budget: &budget)) {
                    read.captions = blocks
                    break
                }
            }
        }
        return read
    }

    /// The captions button and whether captions are on. Nil when there's none, or its state is
    /// unreadable: pressing then could switch captions off.
    private static func captionsToggle(in toggles: [AXUIElement]) -> (AXUIElement, isOn: Bool)? {
        for toggle in toggles {
            var budget = 20
            let description = AX.attribute(toggle, kAXDescriptionAttribute) as? String ?? ""
            guard CallCaptions.isCaptionsToggle(AXNode.snapshot(toggle, depth: 3, budget: &budget), description: description),
                  let value = AX.attribute(toggle, kAXValueAttribute) as? NSNumber else { continue }
            return (toggle, value.intValue == 1)
        }
        return nil
    }

    private static func callWindows(pids: [pid_t], browser: Bool) -> [AXUIElement] {
        pids.flatMap { pid -> [AXUIElement] in
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, 0.2)
            // Electron apps and Chromium browsers only expose web content when asked. The browser
            // flag can disturb window managers, so it's limited to browsers.
            AXUIElementSetAttributeValue(app, "AXManualAccessibility" as CFString, kCFBooleanTrue)
            if browser { AXUIElementSetAttributeValue(app, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue) }
            let windows = AX.attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []
            return browser
                ? windows.filter { MeetingPlatform.looksLikeCall(windowTitle: AX.attribute($0, kAXTitleAttribute) as? String ?? "") }
                : windows
        }
    }

    /// Collects talking labels, and (for browsers) landmark regions that may hold captions.
    private static func walk(
        _ root: AXUIElement, markers: SpeakerMarkers, labels: inout [String], regions: inout [AXUIElement], toggles: inout [AXUIElement],
        findRegions: Bool
    ) {
        var queue: [(AXUIElement, Int)] = [(root, 0)]
        var next = 0
        while next < queue.count, next < nodeBudget {
            let (element, depth) = queue[next]
            next += 1
            for attribute in [kAXDescriptionAttribute, kAXTitleAttribute, kAXValueAttribute] {
                if let label = AX.attribute(element, attribute) as? String, let name = markers.name(in: label) { labels.append(name) }
            }
            if findRegions {
                switch AX.attribute(element, kAXSubroleAttribute) as? String {
                case "AXLandmarkRegion": regions.append(element)
                case "AXToggle": toggles.append(element)
                default: break
                }
            }
            if depth < maxDepth {
                queue.append(contentsOf: AX.children(element).map { ($0, depth + 1) })
            }
        }
    }

    #if DEBUG
    /// One-off dump of a browser call's Accessibility tree, to check what the call UI exposes.
    private static func dumpTree(pids: [pid_t]) {
        var out = ""
        func visit(_ element: AXUIElement, _ depth: Int, _ budget: inout Int) {
            guard budget > 0, depth < 60 else { return }
            budget -= 1
            let fields = [kAXRoleAttribute, kAXSubroleAttribute, kAXDescriptionAttribute, kAXTitleAttribute, kAXValueAttribute]
                .map { (AX.attribute(element, $0) as? String ?? "").replacingOccurrences(of: "\n", with: " ") }
            out += String(repeating: "  ", count: depth) + fields.joined(separator: " | ") + "\n"
            for child in AX.children(element) { visit(child, depth + 1, &budget) }
        }
        for window in callWindows(pids: pids, browser: true) {
            var budget = 20_000
            visit(window, 0, &budget)
        }
        let url = EarshotData.directory.appending(path: "Debug/call-ax-\(Int(Date().timeIntervalSince1970)).txt")
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        do {
            try out.write(to: url, atomically: true, encoding: .utf8)
            log.info("call AX tree dumped to \(url.path, privacy: .public)")
        } catch {
            log.error("call AX dump failed: \(error.localizedDescription, privacy: .public)")
        }
    }
    #endif
}

private extension Duration {
    var seconds: TimeInterval {
        let (s, attoseconds) = components
        return TimeInterval(s) + TimeInterval(attoseconds) / 1e18
    }
}
