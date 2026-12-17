# computer-control

**Proposal for Earshot on macOS** · Based on Earshot `034fce9` and [OpenSky’s 0.9.0 release](https://github.com/saadkamal/opensky/releases/tag/v0.9.0) plus its current documentation. The comparison uses documented behavior, without a hands-on test of OpenSky. Items below are proposed work.

**Ship a local command bar first.** Someone in Safari should be able to type or say “find on page”, enter a search term, scroll, say “a little more”, and stop instantly. Next, let them ask “where’s Search?”, choose a numbered control and save that sequence. All of this should work without a model account or sharing the screen with a provider.

Keep hold-to-dictate, hands-free dictation and meeting capture familiar. Only an explicit command invocation can act on the desktop. A meeting participant saying “click Send”, a pasted quote, a transcript, an MCP request or a summary must never initiate a command. Keep the new capability local to the Mac even when remote notes access is enabled.

## What to reuse and repair

| Earshot today | Implementation consequence |
| --- | --- |
| [CommandMatcher and ActionLibrary](../data/src/voice_actions.rs) handle scoped phrases, menus, saved actions, parameters and app/URL launches. [Settings](../settings.contract) edits multi-step JSON. | Preserve the current order of scoped actions, menu items, global actions and built-ins. Reserve Stop and pending approval responses while a session is active. The editor currently maps unknown step kinds to menu items. Fix that before writing a new kind. |
| [The active command path](../data/src/store_ops.rs) captures context at execution, ignores several native errors, skips Shortcut steps and can still report success. [ClaudeRouter](../data/src/voice_router.rs) has candidate and clarification helpers, but the active no-match branch returns an error. | Make outcomes truthful first. Treat model fallback as new integration work. Correct the Settings promise about Claude learning until verified end to end. |
| [macOS integration](../data/src/macos_ffi.rs) already inspects the focused app and menus, posts keys and pastes. [Speech](../data/src/macos_speech.rs) requests local Apple recognition where supported. | Extend Accessibility (AX) to controls and windows. Local command matching alone cannot guarantee offline speech. |
| [Native HUD](../data/src/macos_hud.rs) renders live panels. [Contract pills](../pills.contract) cover simulated states. [The worker](../data/src/lib.rs) coordinates background jobs. | Test the packaged app as well as Contract scenarios. Prototype editable focus early. Keep blocking AX, capture and model work outside the store lock. |
| [Summaries and agent connections](../README.md) already support multiple CLIs, notes search and MCP. | Reuse model selection patterns and local search. Give desktop assistance separate credentials, permissions and context. A configured summary CLI grants no desktop access. |

## Delivery sequence

Each row has a testable exit condition. Ship the first three together so the new bar has useful commands and action review. Sizes are relative engineering scope. XL items require a prototype before scheduling.

| Milestone | Depends on | Size | Release test |
| --- | --- | --- | --- |
| 0 · Command execution | Existing voice commands | M | A failing first step prevents the next step. Escape works during a wait. |
| 1 · Ask Earshot | 0 | M | Type or speak the same command in Safari. Both reach Safari and leave dictation unchanged. |
| 2 · Local command library | 1 | M | Complete a browser and text-editing exercise with networking disabled and no screen permission. |
| 3 · Show and choose controls | 2 | L | Find a control, show numbers and activate it once. Switching windows invalidates the choice. |
| 4 · Reusable workflows | 2, then 3 for control steps | M | Replay a parameterized search. A missing control stops replay without typing elsewhere. |
| 5 · Local capture | 2 | M | Copy a screenshot and save a short clip. Stop releases capture even during startup. |
| 6 · Optional assistant | 1 for text, 3 and 5 for vision | L | Answer a follow-up without recapturing. A request to point can never click. |
| 7 · Offline bundle and live sessions | 6, with separate release gates | XL | Verify offline operation with egress blocked and live shutdown with a test server. |

**First release cut** covers 0–2. **Second cut** adds 3–4. Capture can proceed alongside control targeting. Text assistance and offline speech can be prototyped early without delaying local features. Keep vision and live sessions behind separate opt-ins.

### 0 · Make every command interruptible

1. Split matching from execution in [store_ops.rs](../data/src/store_ops.rs). Convert existing matches into a typed list of steps. Return a per-step outcome such as completed, dispatched but unverified, cancelled, blocked or failed. Surface the failing step and keep completed steps visible. Show an unsupported-step error initially. In milestone 2, use the [existing Shortcuts list](../data/src/agents_cli.rs) to validate a named Shortcut and run it with explicit approval.
2. Capture the target at invocation, before Earshot takes focus. Track the process, bundle, window and focused element when relevant. Restore and recheck the intended target immediately before dispatch. After a deliberate app switch, wait for the expected app and bind a fresh target. Pause on unexpected changes, including another window of the same app.
3. In [store.rs](../data/src/store.rs) and [lib.rs](../data/src/lib.rs), own one active command session with a unique ID, deadline and cancellation token. Run one step at a time. Stop invalidates pending approvals, timers, streams and late callbacks. Never retry an uncertain click. Report what already ran.
4. Build a fake desktop adapter with scripted focus, permissions, targets, time and input. Run the old command fixtures through it before enabling new actions. Keep old action files readable and untouched on rollback.

### 1 · Add a typed companion to voice commands

- Add **Ask Earshot** to the tray and an independent configurable shortcut with conflict detection. Keep the existing command chord. Provide text input, mic toggle, transcription preview, progress, expandable replies, clarification choices, Stop and Settings. Make the bar movable and remember its position within the visible display.
- Prototype focus return with a real text field, two windows and an input method editor. If the HUD cannot safely host an editor, use a small focused Contract window for typing and the native HUD for progress. Share state via [snapshot.rs](../data/src/snapshot.rs) and [shapes.contract](../shapes.contract).
- Escape stops work, a second press hides the bar. Add tray Stop and a local spoken Stop while listening. Keep meeting Stop distinct. Prevent competing mic sessions and offer typing while meeting audio is active.
- Add skippable setup with a mic test, shortcut rehearsal, permission checks and three practice tasks in a scratch view. Start with a label, a guided highlight on a known practice button and cancellation of a simulated edit. Switch to real control discovery in milestone 3. Include retry, “Test access”, a searchable command guide and quiet launch at login. Reuse the updater. Never start listening or sharing at login.

### 2 · Expand the local vocabulary and review actions

Use [OpenSky’s command catalog](https://github.com/saadkamal/opensky/blob/main/docs/commands.md) as a behavior checklist. Generate help and test cases from the same command definitions.

| Group | Earshot additions |
| --- | --- |
| Launch and navigation | App aliases, standard folders, switch apps, bounded directional scrolling, top/bottom, pages, arrows and a 15-second “a little more” follow-up cleared by Stop or another command. |
| Browser | New/reopen/next/previous/numbered/last tab, back/forward, address bar, find and zoom. Restrict browser shortcuts to recognized apps. |
| Editing | Caret and selection movement, select all, copy, bold/italic/underline, literal typing and validated key chords. Preserve punctuation, Unicode and case in payloads before phrase normalization or vocabulary replacement. |
| Pointer and feedback | Single, double and secondary click at the current pointer, temporary labels, pause on physical keyboard or pointer takeover, adjustable movement tolerance for drift. Distinguish generated input from physical input. |

**Approval rules for all milestones**

- Offer “Ask for sensitive actions” and “Ask for every input”. Start with a small list of known navigation commands eligible for immediate execution. Default unknown effects to review. Show the app, target, exact effect and relevant content. Cancel on timeout, target change or takeover. One approval authorizes one exact step once.
- Always review numbered selections, recording, sharing, sending, moving, payments, deletion, named Shortcuts and uncertain targets. Require a physical click or key for destructive, financial or opaque actions. Restrict voice approval to low-risk prompts during explicit listening. Block secure fields, arbitrary shell execution and unvalidated URL schemes. Omit blanket “Never ask”.
- Test duplicate approval events, interruption between approval and input, stale callbacks and clipboard changes. A dispatched input is insufficient evidence of a successful purchase or save.

### 3 · Point, highlight and choose by number

Build a bounded AX scan of visible controls in the active window. Keep role, name, bounds and identity in memory. Draw a pointer, box, underline or numbered badges in a click-through panel. Start with up to 48 non-overlapping badges valid for 20 seconds. Handle display scaling, multiple monitors and windows moving between displays.

“Point to Search” only marks. “Show numbers” resolves ambiguity. “Click two” consumes the list, previews the target and rechecks its identity and bounds before one AX press. Hide, timeout, scroll or window changes invalidate stale badges. Use a local name and outline for review until capture is available. If AX cannot identify a target, explain why and offer manual selection. Never silently escalate to screenshot sharing.

### 4 · Extend saved voice commands

Add list, run, edit, duplicate and confirmed delete from the bar. Keep spoken creation and Undo. Preview a definition without running it. Support named literal inputs, short waits, wait-for-control, expect-control, click-by-name and type steps. Limit new workflows to eight steps, bounded waits and no recursion. Bind control names afresh on every run. Never persist badge numbers, runtime values or screen images.

Example: save **Find on page** with a browser scope, Find shortcut, wait for the search field, then type the supplied query. Run it with “delete everything” as the query and verify those words appear literally. Test missing fields and a manual tab change. Extend the Rust serializer and Contract editor together, reject invalid definitions and preserve unsupported files read-only.

### 5 · Add deliberate screen capture

Prototype native macOS capture behind a separate permission. Support a chosen window or display, a screenshot copied to the clipboard with a replacement warning, region copy and a silent 1–15 second clip saved to Movies. Show the source, destination, countdown and Stop. Exclude Earshot overlays and test denied access, display removal, interrupted startup and failed writes. Keep these files separate from meeting recordings. Local capture grants no provider permission.

### 6 · Add assistance in increasing order of access

1. **Text first.** Start with a local Ollama adapter and a compatible endpoint. Pass only the request and necessary candidate descriptions. Accept structured replies, clarification or a validated action proposal. Reuse the same executor and approvals. Keep up to four exchanges in memory, clear on Stop or provider change, and answer history questions without observing the desktop again.
2. **Provider choice.** Add model discovery, connection tests, capability checks, custom instructions, Keychain storage and a clear data destination. Prioritize OpenAI and Google, then compatible presets for OpenRouter, Vercel, DeepSeek, TrustedRouter, Azure, LM Studio, vLLM and MonstarX. Verify tool, image and streaming support per model. Investigate ChatGPT account access separately and ship only with a supported sign-in path. No automatic provider fallback.
3. **Vision on request.** Offer a preview of the selected window or crop and separate consent for control labels. Treat screen text as untrusted content. Start with explanations and pointing. Permit a proposed action only after fresh local target verification. For multi-step requests, inspect the expected effect after each step, bound time and steps, and pause on uncertainty.
4. **Earshot-specific extension.** Let the user explicitly select a meeting, find their open actions locally and preview a draft in the focused editor. Require separate consent to share excerpts or send anything. Keep this optional and out of the first release.

### 7 · Make offline and live modes independent

- **Offline speech and vision.** Offer local-only Apple recognition where available and optional Whisper for unsupported locales. Prototype a downloadable small vision model on Apple silicon. Check license, disk space, checksum, memory, battery, startup and accuracy before bundling. Support cancel, resume and removal. Block network fallback in offline mode, including external summaries triggered by this feature. Explain when typing is the only offline option.
- **Live conversation.** Pilot one of Gemini Live or OpenAI Realtime, then qualify the other. Require explicit start, identify the recipient, show continuous mic and screen indicators, offer separate mute and stop-sharing controls, and impose a session limit with usage feedback. Stop, lock, settings, disconnect or sleep must release streams and revoke pending actions. Require a fresh start after interruption. Never include meeting audio.
- **Languages.** Externalize new strings from the first milestone. Separate interface locale, speech recognition, local phrase packs and reply language. Pilot English, Korean and both Chinese scripts with native review, number recognition and fallback tests. Expand guides and phrase packs based on demand.

## Verification and release gates

- Run `bun run setup` once, then `bun run verify` for Rust and Contract coverage. Add cases to [app.test.contract](../app.test.contract) for typed and spoken parity, permissions, approvals, cancellation, errors and existing dictation and meeting flows.
- Run `bun run build` and `python3 scripts/test-mac.py`. Extend the packaged smoke test with a disposable two-window fixture. Exercise Safari, TextEdit and a non-native app manually with synthetic content. Check both the live HUD and the Contract view. Use [the local test call](../README.md#local-test-call) to catch recording regressions.
- Block release on any wrong-window input, repeated side effect, dispatch after cancellation, unexpected egress or lingering stream in the fixture suite. Record local median and p95 command latency, Stop latency and target accuracy against a fixed baseline. Keep diagnostics free of transcripts, field values, credentials and screenshots.
- Gate new command groups independently. Roll back by disabling the group while retaining saved definitions. Preserve existing command matching, dictation, note capture, summaries and MCP throughout.

## Scope and references

Keep Exact 3 and Rust. Defer Windows and Linux ports until there is a maintained native adapter, packaging and test matrix for each. Defer unattended actions, always-on listening and unverified coordinate clicks. These exclusions keep the initial release useful without expanding background access.

Additional references include [OpenSky setup and providers](https://github.com/saadkamal/opensky#quick-start), [screen inventory](https://github.com/saadkamal/opensky/blob/main/design/SCREENS.md), [implementation status](https://github.com/saadkamal/opensky/blob/main/DESIGN.md#whats-built), [local models](https://github.com/saadkamal/opensky/blob/main/docs/local.md), [data sharing and approvals](https://github.com/saadkamal/opensky/blob/main/SECURITY.md) and [reliability priorities](https://github.com/saadkamal/opensky/blob/main/ROADMAP.md).
