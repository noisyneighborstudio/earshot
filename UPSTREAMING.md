# Upstreaming Plan: Desktop Utility Primitives for Exact (`expo/exact`)

> These notes describe the earlier Exact 2 port. See [Development](README.md#development) for the current Exact 3 build.

Porting **NN Earshot** (a macOS menu-bar dictation, call-recording, voice-command, and MCP notes utility) pixel-for-pixel onto **Exact** without a single line of app-level Swift proved that Exact's Contract + Forma + Rust `DataSource` model already handles **~85% of a complex desktop utility cleanly**:

- `-exact-menu="status"` + `popover="auto"` delivered an `NSStatusItem`-anchored `.transient` `NSPopover` with 18pt template SVG tinting matching SwiftUI's `MenuBarExtra(.window)`.
- `host.macos.activationPolicy: "accessory"` + `host.macos.window.keepRunning: true` + `focus()` matched `LSUIElement` menu-bar-only lifecycle without custom `NSApplicationDelegate` code.
- `@exact/speech-recognition` + `@exact/media-capture` wrapped Apple's on-device `SpeechAnalyzer` / `DictationTranscriber` with contextual vocabulary out of the box.
- `contract::build_rust` (`data/build.rs`) generated zero-drift Rust structs for every Contract `shape`.

The remaining **~15%** required hand-written Rust/C/Objective-C FFI in `data/src/macos_ffi.rs` and `data/src/macos_audio_ui.rs`, or exposed friction in Exact's build/test harness. Below are the **9 upstreaming proposals** ranked by leverage across desktop apps, each with concrete Contract/package API surface, cross-platform semantics, security/grant model, and `EXACT_AGENT` determinism.

---

## 1. Chromeless / HUD Floating Panels (`windowKind="hud"` or `"chromeless-panel"`)

### Gap Observed
Exact routes support `windowKind="panel"` (`link target="overlay"` / `target="pill"`), which creates a floating `RoutePanel` (`NSPanel`) with `[.titled, .closable, .resizable, .utilityWindow, .hudWindow, .nonactivatingPanel]`.
Two limitations prevent menu-bar utilities from using `RoutePanel` for live HUDs:
1. **`windowKind="panel"` can only be opened by a user clicking a `<link>`** (`contract/lower/src/handlers.rs`: `windowKind="panel" belongs on a link whose press opens the panel`); there is no programmatic `openPanel(href, target)` / `closePanel(target)` action or task command that a background hotkey, launch splash, or call-detection event can trigger when no main window is open.
2. **Chromeless/transparent HUD presentation**: Desktop overlays — dictation pills, live caption bars, Spotlight/Raycast launchers, screen-recording controls — require `.borderless | .nonactivatingPanel`, transparent window backing (`isOpaque = false`, `backgroundColor = .clear`), `.statusBar` level with `.canJoinAllSpaces | .fullScreenAuxiliary`, and screen-edge docking without hardcoding pixel coordinates.

In Earshot (`data/src/macos_hud.rs`), we worked around this by hosting borderless transparent `NSPanel` HUDs directly from Rust on live macOS runs while keeping `/overlay` and `/pill` as Contract routes (`pills.contract`) for `agent` and `test`.

### Proposed Upstream Design
1. **Programmatic Panel Lifecycle + Chromeless Presentation**:
   Add `openPanel(href, target, kind="hud" | "panel", anchor?)` and `closePanel(target)` commands callable from Contract `action`s and `task`s, and extend `windowKind` with **`windowKind="hud"`** (or orthogonal `windowChrome="none"` + `windowBackground="transparent"`):
   - **macOS**: `NSPanel` with `[.borderless, .nonactivatingPanel]`, `isOpaque = false`, `backgroundColor = .clear`, `level = .statusBar`, `collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]`, `hidesOnDeactivate = false`, `isMovableByWindowBackground` driven by `app-region="drag"`.
   - **Windows**: `WS_POPUP` + `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` with DWM transparent composition (`DwmExtendFrameIntoClientArea` / DirectComposition alpha).
   - **Linux (Wayland / X11)**: `zwlr_layer_shell_v1` overlay layer (`keyboard_interactivity = none` unless focused) on Wayland; `_NET_WM_WINDOW_TYPE_DOCK` / override-redirect RGBA visual on X11.
   - **Web**: fixed viewport overlay portal (`position: fixed; pointer-events: none` outside interactive children).
2. **Declarative Edge Anchor (`windowAnchor`)**:
   Add `setWindowAnchor(edge: "top" | "bottom" | "left" | "right" | "center", offset?: number)` in `@exact/window-management` using `NSScreen.visibleFrame` / `MONITORINFO.rcWork` so apps never compute raw multi-display coordinates by hand.

---

## 2. `@exact/global-shortcuts`: Push-to-Talk Modifier Keys (`Fn`/`Globe`) & Scoped Escape Capture

### Gap Observed
`@exact/global-shortcuts` already supports press-and-release (`keydown` + `keyup`) for chords and single right-hand modifiers (`MetaRight`, `AltRight`, `ShiftRight`, `ControlRight`), which is close to push-to-talk needs. Two gaps forced a custom `CGEventTap` thread in `data/src/macos_ffi.rs`:
1. **`Fn` / Globe key (`keyCode 63`, `NX_SECONDARYFNMASK`)** is the default push-to-talk key for macOS dictation utilities, and **modifier+modifier** holds (`Fn+Control` for voice commands) cannot be expressed as a standard key chord.
2. **Dynamic `Escape` swallowing while a session is active**: While dictating in another app, pressing `Escape` should cancel dictation *without* also dismissing the underlying app's modal dialog or sheet.

### Proposed Upstream Design
- Extend `@exact/global-shortcuts` key grammar on macOS to accept `"Fn"` and `"Fn+Control"` (backed by a passive/listen-only `CGEventTap` when `Fn` is registered, surfacing `reason: "input-monitoring-denied"` in registration state when `CGPreflightListenEventAccess()` is false).
- Add `captureKey("Escape", enabled: bool)` (or a `cancelShortcut` option on an active shortcut hold) that intercepts `Escape` only while an active push-to-talk / modal HUD session is open, auto-releasing on window hide, focus loss, or timeout so a hung state can never trap `Escape`.
- Under `EXACT_AGENT`, expose synthetic shortcut press/hold/release via `prefer extension global-shortcuts...` or `type app globalkey "Fn" for 500`.

---

## 3. `@exact/desktop-accessibility`: Focused Text Context, Menu Bar Introspection & Text Insertion

### Gap Observed
`@exact/desktop-accessibility` currently exposes `desktopAccessibilityStatus()`, `requestDesktopAccessibility()`, and `elementAtPoint({ x, y })` (returning hit-tested `{ role, subrole, title, description, value, enabled, focused, pid, appName, bundleId, frame }`).
Cross-app utilities (dictation tools, writing assistants, command palettes, screen readers) need three additional capabilities that Earshot implemented via `AXUIElement`, `UCKeyTranslate`, `CGEventPost`, and `NSPasteboard` in `data/src/macos_ffi.rs`:
1. **Focused element & text-before-caret**: Reading the frontmost app (`bundleId`, `appName`, browser document `AXURL`) and up to *N* characters before the current selection (`kAXFocusedUIElementAttribute` + `kAXSelectedTextRangeAttribute` + `kAXStringForRangeParameterizedAttribute`) to compute smart leading spacing/capitalization and detect user corrections.
2. **Frontmost app menu-bar enumeration & invocation**: Listing enabled menu paths (`File › Export as PDF…`) and triggering `kAXPressAction` by path.
3. **Cross-app text insertion & keystroke dispatch**: Pasting text into the active app via transient clipboard (`org.nspasteboard.TransientType` + full item snapshot/restore after paste) and synthesizing standard shortcut chords (`⌘D`, `⌘⇧N`).

### Proposed Upstream Design
Split cleanly by permission grant so read-only inspection and active automation stay auditable:
- **In `@exact/desktop-accessibility`** (existing `device.desktop-accessibility` grant):
  - `focusedContext({ maxLeadingChars?: number })` → `{ appName, bundleId, pid, windowTitle, documentUrl?, role?, editable: bool, textBeforeSelection?, selectedTextLength? }`.
  - `applicationMenus({ pid?: number })` → `{ items: MenuItemPath[] }` (`path: string[]`, `shortcut?: string`, `enabled: bool`).
- **New `@exact/desktop-automation` (or explicit `device.desktop-control` grant)**:
  - `insertText({ text: string, mode?: "paste-restore" | "accessibility-set" })` → `{ inserted: bool, method: string }`, implementing transient pasteboard markers (`org.nspasteboard.TransientType` on macOS, `ExcludeClipboardContentFromMonitorProcessing` on Windows) and restoring previous clipboard items automatically.
  - `pressMenuItem({ path: string[], pid?: number })` → `{ ok: bool }`.
  - `sendKeyChord({ chord: string })` → `{ ok: bool }` (using layout-aware key translation).
- **`EXACT_AGENT` Test Double**: Deterministic virtual target app state (`prefer extension desktop-accessibility.focus={...}`) recording inserted strings and invoked menu items in `state` for hermetic Contract tests.

---

## 4. System / Process Audio Loopback & Active-Call Detection (`@exact/media-capture` or `@exact/system-audio`)

### Gap Observed
`@exact/media-capture` captures microphone input (`getUserMedia(audio=true)`) and `@exact/speech-recognition` transcribes a `MediaStreamTrack` locally. However, meeting/call recorders and live captioners also need:
1. **System or per-process audio loopback** (macOS 14.2+ `CATapDescription` + `AudioHardwareCreateProcessTap` + private aggregate device; Windows `ActivateAudioInterfaceAsync` process loopback; Linux PipeWire sink monitor) exposed as a standard `MediaStreamTrack` that plugs straight into `@exact/speech-recognition` and `@exact/recording`!
2. **Active audio-input client enumeration** (`kAudioHardwarePropertyProcessObjectList` + `kAudioProcessPropertyIsRunningInput`) to detect when Zoom, Teams, FaceTime, Webex, Discord, or a browser tab starts or ends a call without polling microphone hardware ourselves.

### Proposed Upstream Design
- Extend `@exact/media-capture` with `getSystemAudioMedia({ includeProcesses?: number[], excludeCurrentApp?: bool })` returning a standard `MediaStream` whose `track.id` works directly with `startSpeechRecognition(track=...)` and `@exact/recording`!
- Add `audioActivity()` resource / stream listing active audio input/output processes (`{ pid, bundleId?, isRunningInput, isRunningOutput }`) gated by a `device.system-audio` grant and `NSAudioCaptureUsageDescription` in `strings/en.json`.
- **Background speech recognition on desktop (`@exact/speech-recognition` + `@exact/media-capture`)**: Currently `@exact/speech-recognition` declares `"foreground": true` and aborts every active recognition when the app is not frontmost (`SpeechRecognition.swift:313` — LLP 1133.012 D10), and `@exact/media-capture` requires `context.foreground` on track starts. For desktop menu-bar dictation & meeting utilities (`activationPolicy: "accessory"`), another app (Slack, Zoom, IDE, browser) is *always* frontmost while transcribing. Supporting an explicit `device.microphone-background` / `background: true` grant on macOS/Windows/Linux desktop hosts would eliminate Earshot's direct `AVAudioEngine` + `SFSpeechRecognizer` Rust bridge (`data/src/macos_speech.rs`).

---

## 5. `test macos` Window Visibility Under `host.macos.activationPolicy: "accessory"`

### Gap Observed
Setting `"activationPolicy": "accessory"` in `app.json` rightly suppresses the Dock tile and opens no main window on launch. However, `bun exact.mjs test macos` runs `--chrome platform`, which dispatches real AppKit mouse events into the session's `NSWindow`. Because the window starts hidden under `"accessory"`, every `tap` in `app.test.contract` fails unless the app calls `focus()` itself during test setup.

### Proposed Upstream Design
- In the macOS test/agent harness (`EXACT_AGENT=1`), when a test executes `at "<path>"` or `size <w>x<h>` (unless testing cold launch window-hidden state explicitly via `--headless-accessory` or `expect window visible == false`), automatically order the target route's backing window into an offscreen/non-activating visible test surface (or let `--chrome platform` synthesize against the hidden route window) so `activationPolicy: "accessory"` apps pass `bun exact.mjs test macos` without adding `focus()` hooks for test URLs.

---

## 6. Bundled Companion CLI / MCP Binaries in `host.macos.resources` (or `host.macos.binaries`)

### Gap Observed
`app.schema.json` restricts `host.macos.resources[].to` to `^(Resources|Helpers|Frameworks)/...`, rejecting `"MacOS"` (`Contents/MacOS/<binary>`).
Many macOS developer tools and AI-integrated apps bundle a companion CLI or stdio MCP server (e.g. `Contents/MacOS/earshot-mcp`, `VS Code`'s `Contents/Resources/app/bin/code`, `1Password`'s helper). In addition:
- External binaries placed via `resources` must be built ahead of `bun exact.mjs mac` and signed inside-out before signing the outer `.app` bundle.

### Proposed Upstream Design
Add a first-class **`host.macos.helpers` / `rust.bins`** field in `app.json`:
```json
"rust": {
  "data": { "crate": "earshot-data", "type": "earshot_data::EarshotData" },
  "bins": [
    { "name": "earshot-mcp", "macosPath": "MacOS/earshot-mcp" }
  ]
}
```
- `bun exact.mjs mac` (and `windows` / `linux`) compiles declared `rust.bins` targets in the same Cargo workspace invocation, installs them with `0755` permissions into `Contents/MacOS/<name>` or `Contents/Helpers/<name>`, and signs them with Hardened Runtime inside-out before signing the outer bundle.

---

## 7. `EXACT_AGENT` Storage Isolation Default for Rust `DataSource`

### Gap Observed
When `bun exact.mjs agent macos` or `bun exact.mjs test macos` runs *without* an explicit `--storage <name>` flag, `DataSource::configure_storage(dir)` is not invoked before `Default::default()` / `call()`. A Rust `DataSource` that defaults to `~/Library/Application Support/<AppName>` can inadvertently read or mutate the developer's live user data during automated tests unless the author remembers to check `std::env::var_os("EXACT_AGENT")` manually (which we guarded in `data/src/store.rs` and `data/src/store_ops.rs`).

### Proposed Upstream Design
- Always invoke `DataSource::configure_storage(ephemeral_temp_dir)` under `EXACT_AGENT` (both `agent` and `test` runs), using a fresh per-test temporary directory when `--storage` is omitted, and document in `docs/reference.md` ("Rust data sources") that persistent storage should *only* initialize from the path handed to `configure_storage`.

---

## 8. Native-Only Rust `DataSource` ergonomics (`wasm32` Stub Generation or `--without web` Clarification)

### Gap Observed
- `docs/start-here.md` ("Platform checks") states that a native-only app does not need a web build, yet `bun exact.mjs update --without web` refuses (`the web host is the dev loop's and the agent's, so it stays`), and `bun exact.mjs verify` compiles `data/` to `wasm32-unknown-unknown`.
- Any macOS/Windows/Linux Rust `DataSource` using `libc`, `std::process::Command`, Unix sockets, or OS FFI must manually `#[cfg(target_os = "macos")]`-gate every OS module and avoid `uuid/v4` or `chrono/clock` features on `wasm32` so `verify` can compile the wasm target.

### Proposed Upstream Design
- Keep `host.web` for `verify`'s layout/contrast/a11y checks (which proved genuinely valuable for catching layout bugs in Earshot!), **and**:
  1. Document the `#[cfg(not(target_arch = "wasm32"))]` pattern + `exactTime()` / `DataSource` host-clock discipline right in `docs/reference.md` under "Rust data sources".
  2. Optionally allow `"rust": { "data": { ..., "webStub": "default" } }` where `wasm32` builds auto-stub `DataSource` responses or run against a fixture replay while native hosts link the full OS crate.

---

## 9. `-exact-menu="status"` Direct SVG `<image>` Support & Diagnostic (`ChooserMac.swift` / Lowering)

### Gap Observed
Placing `<image "assets/MenuBarIdle.svg" width=18 height=18>` inside `button -exact-menu="status" aria-label="Earshot"` compiled with zero warnings and passed `test macos`, yet at runtime on macOS `NSStatusItem` displayed the text `"Earshot"` instead of the icon!
Inspecting `ExactKit/Mac/StatusItemsMac.swift` and `ChooserMac.swift:200-206` revealed why:
- `MenuHost.image(of:)` handles `symbol:*` (`FaceSymbol` / `app.forma` `icons`) and `img.raster` (PNG bitmaps), **not** `img.svg` (`<image "assets/*.svg">`), returning `nil` so `StatusItemHost` falls back to `button.title = drawn` (`aria-label`).
- Furthermore, when `button -exact-menu="status"` is a native button (without `appearance="none"`), `ChooserMac.swift:202` calls `FaceSymbol.image(symbol)` with `defaultPoints` (`13pt`) rather than `18pt` (`NSStatusBar` icon height).
- Converting the 3 menu-bar SVGs to pure single-`<path fill-rule="evenodd">` templates and binding them in `app.forma` (`menubar.idle = icon(svg "MenuBarIdle.svg")`) with `font-size=18 width=18 height=18` rendered crisp 18pt vector template icons in `NSStatusItem`.

### Proposed Upstream Design
1. In `ExactKit/Mac/StatusItemsMac.swift` / `ChooserMac.swift`:
   - Pass `points: 18` (Apple's standard menu-bar glyph height) when resolving `FaceSymbol.image` for `StatusItemHost`, rather than `13pt` menu-row default.
   - Support `img.svg` rasterization/vector fallback in `MenuHost.image(of:)`, **or** emit a compile-time `lower-status-image-svg` diagnostic when `<image "*.svg">` is placed inside `-exact-menu="status"`, pointing directly to `app.forma` `icons` (`symbol:<name>`).

---

## 10. Small Polish Diagnostics Discovered During Port

1. **Forma `-exact-tint` Hint**: Contract view styles accept `-exact-tint`, while `app.forma` requires `AccentColor` and fails with `forma-unknown-token: -exact-tint`. Adding a targeted `did you mean AccentColor?` hint in Forma's diagnostic will save an immediate lookup.
2. **Grouped-List Multi-Paragraph Section Footer**: `lower-grouped-list` requires a `<section>` footer (`<footer slot="footer">`) to hold a single `<text>` node. Allowing `white-space="pre-line"` worked cleanly once discovered; mentioning `white-space="pre-line"` in the `lower-grouped-list` diagnostic message makes multi-line settings footers effortless.
3. **Headless / Asleep-Display `agent macos` Screenshot Hint**: When a Mac's display is asleep, `screenshot <png> window` errors with an empty WindowServer capture, whereas `screenshot <png>` (without `window`) renders the `NSView` buffer directly and succeeds offscreen. Mentioning `drop 'window' to capture the view buffer offscreen` in that error message would immediately unblock unattended/CI runs.
