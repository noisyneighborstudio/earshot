# Computer-control implementation and release checks

This branch implements a development preview of the [macOS plan](computer-control.md). **Release is blocked.** The live focus, speech and capture gates below are open. [Using the preview](../README.md#ask-earshot-development-preview) covers consent, commands and limits.

| Milestone | Implemented | Remaining work before release |
| --- | --- | --- |
| 0 | Typed steps, distinct outcomes, one cancellable session, guarded dispatch, retained AX identities and a fake adapter | Verify focus transitions and stop timing in real applications. Check unexpected window switches during AX and speech startup. |
| 1 | Tray and shortcut, editable nonactivating AppKit panel, on-device bar mic, practice, system shortcut checks, access checks, guide and login item | Validate actual input-method composition, shortcut conflicts with other apps, the login experience and the listening HUD. |
| 2 | Local catalog, aliases, scoped browser keys, literal AX edits, pointer hit tests, scroll follow-ups, physical approval per reviewed step, Shortcut validation | Verify Safari, TextEdit and a non-native app with egress blocked. Check actual key layouts, clipboard races and Shortcuts errors. |
| 3 | Optional bounded AX scan, highlight, up to 48 numbered controls, 20-second expiry and single-use reviewed press | Check multi-display scaling, occlusion, control movement and same-app tab or window switches. No screenshot fallback. |
| 4 | List, preview, edit, draft duplicate, confirmed delete and replay by phrase. Wait, type, expect, wait-for-control and click-by-name steps | Verify replay against real search controls. Accessibility names and writable attributes vary by app. |
| 5 | Optional ScreenCaptureKit window/display capture, numeric window crops and silent clips to Movies | Test permission denial, actual image contents, clipboard replacement, interrupted startup, display removal, failed writes and stream cleanup. Clips use macOS 15+ recording output. |
| 6 | Optional text assistant with structured replies, scoped clarification, a text-only follow-up field, five reviewed proposals, local and HTTPS presets, Keychain configuration, discovery, per-model probes and separately gated local meeting drafts, image explanations and label-based pointing | Verify provider compatibility and Keychain behavior on a signed build. Verify draft placement in real editors. Verify actual capture, preview fidelity, provider consent and control identity with synthetic windows. Screen requests stay read-only. Multi-step model actions with effect checks remain open. |
| 7 | On-device bar mic, offline provider block, local Apple Vision text recognition, separate language choices, partial bar translations and 1–48 badge phrases in four pilots | Native language review and localization, model packaging and qualification, downloadable vision, Whisper and live sessions remain open. No live mic or screen transport is enabled. |

## Verification record

- `bun run setup`, `bun run verify`, `bun run build` and `python3 scripts/test-mac.py` passed on the development Mac. The packaged smoke test runs with `EXACT_AGENT=1`. Its separate AppKit fixture uses two disposable windows and substitutes focus data. It does not post input to other apps.
- Loopback fixtures verified that an imperative stays text, model IDs are filtered, redirects are rejected and Stop closes a stalled connection. The 25 other command tests passed with outgoing connections denied using `sandbox-exec`. The AppKit fixture checks that a follow-up uses the reply path and a long review stays unarmed until its final page. A synthetic bitmap checks preview placement and dismissal, including stale callbacks. The panel fixture runs with outbound IP traffic blocked and Offline commands enabled. Apple Vision fast recognition read a synthetic English sample. Accurate recognition exceeded the ten-second fixture deadline twice.
- The synthetic baseline used 200 alternating allowed and changed-target trials of “find on page” on a debug build. All 200 dispatch decisions matched the expected outcome. Median and p95 planning plus fake dispatch were 8.9 and 10.2 microseconds. Token invalidation was below timer resolution at the median and 42 ns at p95. These measurements exclude AX, Speech, AppKit, process scheduling and human review. Run `scripts/exact3.sh cargo test synthetic_command_baseline -- --nocapture` to repeat. Measure real invocation-to-dispatch and Escape-to-stop separately before release.
- macOS reported no Accessibility or Input Monitoring access for the fixture process. The additional two-voice regression reported “Siri and Dictation are disabled” and was terminated after it stalled. Repeat the [local test call](../README.md#local-test-call) with system permissions enabled.

## Provider qualification

The preview uses [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) and the [Gemini compatibility API](https://ai.google.dev/gemini-api/docs/openai). No account credentials were used in development tests. [Sign in with ChatGPT](https://developers.openai.com/siwc/quickstart) describes a separate authorization flow with Responses API scopes for ChatGPT plan usage. This preview only accepts provider API keys. Do not import credentials from other apps.

With disposable credentials on a signed build, verify add, update, removal and isolation across destinations. Run discovery and each synthetic probe separately on the exact model. Check the provider’s request log for a single approved destination and no fallback. Confirm an ordinary question cannot request an input, then test “find on page” using `/suggest` and change windows during the second review. Check that Reply works with no new desktop access. Stop, reopen and verify the conversation is gone.

## Manual gate

Use synthetic content and two disposable windows. Capture only aggregate times, app categories and success counts. Never log text, credentials or screenshots.

1. Check typed and spoken “find on page” in Safari, then type a Unicode query, scroll and repeat within 15 seconds. Repeat after 15 seconds and after Stop. Confirm that ordinary dictation still inserts text.
2. Switch windows while the bar is open, during a wait and during approval. Change the clipboard and move the pointer during approval. Confirm zero later input. Repeat with two windows of the same app. Try a secure field and a missing control.
3. Enable control targeting. Highlight Search without activating it. Show numbers, select a badge, confirm once and repeat the same approval. Verify one press. Scroll or move the window and verify that the old badge cannot be used.
4. Save a Safari-scoped workflow with a Find chord, a wait for the actual focused search field by AX name and a type step containing `{query}`. Use “delete everything” as the query. Verify it appears literally. Repeat with an absent field and a manual tab change.
5. Enable local capture separately. Verify clip duration, silence, output location and overlay exclusion. Stop immediately on startup and confirm the macOS capture indicator clears. Verify capture never sends data to a provider.
6. Verify a crop matches the preview and only reaches the selected test server after the second approval. Cancel each review separately. For label-only pointing, try returning a click or an invalid index from the server. Confirm no screen image, click or reusable selection. Change the window between request and reply.
7. Enable Meeting drafts and choose a synthetic meeting with checked, unchecked and unassigned items. Verify that only unchecked items for Me appear in the approved editor and that no send action follows.
8. While a meeting records, verify that only typing is available in the bar. Confirm meeting speech, pasted text, notes, summaries and MCP proposals cannot run commands. Test the separate Stop controls.

Any wrong-window input, repeated effect, post-cancellation dispatch, unexpected egress or lingering stream blocks release. Disable affected groups from the bar’s Settings menu. Saved definitions stay on disk.
