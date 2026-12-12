# Earshot

Menu-bar dictation for macOS, built on [Exact](https://github.com/expo/exact) (Contract UI + Rust, zero Swift). Hold a key, talk, release: your words are transcribed on-device and pasted at the cursor. Meeting notes are summarized by Claude.

## Run

```sh
bun exact.mjs mac --variant dev --run   # build and launch NN Earshot Dev (separate TCC grants)
bun exact.mjs dev --mac --variant dev   # live-reload Contract edits in place
bun exact.mjs test macos                # end-to-end AppKit UI test suite
bun exact.mjs verify                    # light/dark, two widths, accessibility & largest text size
```

First launch: grant Microphone, Accessibility and Input Monitoring from the menu. The on-device speech model downloads automatically. Meeting notes and titles use the Claude Code CLI (`claude`) with your existing login; no API key.

Development builds use the `dev` variant (**NN Earshot Dev**, `studio.noisyneighbor.earshot.dev`) so macOS TCC privacy grants and settings stay separate from an installed release of **NN Earshot** (`studio.noisyneighbor.earshot`), while reading the same notes in `~/Library/Application Support/Earshot`. Automated test and agent runs isolate storage automatically so live notes are never touched.

## Use

- **Hold fn** (configurable): dictate; release to insert.
- **Double-tap fn**: hands-free; press again to finish.
- **Hold fn + ^**: voice command (menu items in the frontmost app, opening apps/URLs, custom workflows, or natural-language routing).
- **Esc**: cancel.

If fn opens the emoji picker, set System Settings › Keyboard › "Press 🌐 key to" → "Do Nothing".

## Use your notes from any agent

Earshot ships a read-only MCP server, `earshot-mcp`, inside the app. Agents (Claude Code, Codex, Cursor, VS Code, Claude Desktop, …) can search your meeting notes, transcripts, action items and dictations. It runs locally over stdio, reads `~/Library/Application Support/Earshot`, and never writes there.

**One click:** Settings › Agents. Each agent gets an Install button and shows whether it's connected. Move NN Earshot to Applications first, because agents launch the helper from that path.

**By hand** (the helper is at `/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp`):

| Agent | Install |
|---|---|
| Claude Code | `claude mcp add --scope user earshot -- "/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp"` |
| Codex | `codex mcp add earshot -- "/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp"` |
| Cursor | Settings › Agents › Install (opens Cursor's install link), or add the JSON below to `~/.cursor/mcp.json` |
| VS Code | Settings › Agents › Install (opens `vscode:mcp/install`), or run **MCP: Add Server…** with the command above |
| Claude Desktop | Settings › Agents › Install: Earshot opens its bundled `NN Earshot.mcpb` (Developer ID-signed in releases) in Claude Desktop, which asks you to confirm. The extension runs the helper from `NN Earshot.app` in `~/Applications` or `/Applications`. Or add the JSON below to `claude_desktop_config.json` and restart Claude |

```json
{
  "mcpServers": {
    "earshot": {
      "command": "/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp"
    }
  }
}
```

| Tool | What it does |
|---|---|
| `search_notes` | Ranked search over titles, people, notes, action items and transcripts. Keyword ranking (BM25) is fused with on-device NaturalLanguage sentence embeddings. Filters: date range, kind, participant, platform, folder, starred, status |
| `list_meetings` | Newest first, with the same filters and paging |
| `get_meeting` | Notes markdown and metadata. The transcript is optional and paged, with speakers and timestamps |
| `list_action_items` | Open, done or all, filtered by owner, participant, meeting or date |
| `search_dictations` | Dictation history, filtered by text, app or date |

There are also resources (`earshot://meeting/<id>`, the notes plus the full transcript) and a `meeting_brief` prompt (person, topic) that collects your recent meetings with someone.

Example prompts:

- "What did we decide about pricing last week?"
- "What do I owe Dana? Check my open action items."
- "Brief me before my 1:1 with Kim." (or use the `meeting_brief` prompt)
- "Find where someone mentioned the Q3 budget in a call, and quote it."

A meeting with status `recording` is still being recorded, or Earshot quit during it. Its transcript is partial and it has no notes yet. If a file can't be read, results list it under `unreadable_files` and leave it out.

## How it works

| Stage | File |
|---|---|
| Views, navigation, menu-bar popover, floating pills & settings | `app.contract`, `tray.contract`, `sidebar.contract`, `home.contract`, `meetings.contract`, `meeting_views.contract`, `screens.contract`, `settings.contract`, `pills.contract`, `app.forma` |
| On-device transcription (Apple SpeechAnalyzer via Exact) | `@exact/speech-recognition`, `@exact/media-capture` |
| Global hotkey (`CGEventTap` on its own run-loop thread) | `data/src/macos_ffi.rs` |
| Focused app, menu bar & call captions (Accessibility) + paste with clipboard restore | `data/src/macos_ffi.rs`, `data/src/model_dictation.rs`, `data/src/model_audio.rs` |
| System call-audio process tap (`CATapDescription`) & borderless HUD chrome | `data/src/macos_audio_ui.rs` |
| Voice command matching, workflow runner & learning | `data/src/voice_actions.rs`, `data/src/voice_router.rs` |
| Meeting notes, titles, action-item tracking & store | `data/src/model.rs`, `data/src/store.rs`, `data/src/store_ops.rs` |
| Hybrid BM25 + `NLEmbedding` index & stdio MCP server (`earshot-mcp`) | `data/src/notes_index.rs`, `data/src/bin/earshot_mcp.rs` |
| Exact gap analysis & upstreaming roadmap | `UPSTREAMING.md` |

## Releases

Every push to `main` runs `.github/workflows/release.yml`: Rust + AppKit Contract tests, then semantic-release. Conventional commits pick the version (`feat:` minor, `fix:` patch, `!` major); a push with no releasable commits publishes nothing. `CFBundleVersion` is the workflow run number, which only increases.

- `scripts/release-prepare.sh` builds the release `earshot-mcp` helper, signs `NN Earshot.mcpb`, builds `NN Earshot.app` via `bun exact.mjs mac`, Developer ID-signs, notarizes and staples it when the notary secrets exist, and zips it.
- `scripts/publish-appcast.sh` signs the zip with the Sparkle EdDSA key, verifies it against `SUPublicEDKey`, uploads it and `appcast.xml` to the Cloudflare R2 bucket `earshot-releases` (`https://earshot-updates.noisyneighbor.studio/appcast.xml`), and links the download from the GitHub release.

| Secret | What |
| ------ | ---- |
| `DEVELOPER_ID_CERTIFICATE_BASE64` | Developer ID Application certificate + private key as .p12, base64 |
| `DEVELOPER_ID_CERTIFICATE_PASSWORD` | the .p12 export password |
| `BUILD_KEYCHAIN_PASSWORD` | any random string (throwaway CI keychain) |
| `DEVELOPER_ID_APPLICATION` | identity name, e.g. `Developer ID Application: Name (TEAMID)` |
| `SPARKLE_PRIVATE_KEY` | `generate_keys --account earshot -x <file>` |
| `CLOUDFLARE_API_TOKEN` | Cloudflare API token with Workers R2 Storage: Edit (account `76a59d23…`) |
| `NOTARY_KEY_P8`, `NOTARY_KEY_ID`, `NOTARY_KEY_ISSUER` | App Store Connect API key; without them builds are signed but not notarized |
