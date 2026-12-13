# Earshot

[Download Earshot](https://earshot.tv/) · [Connect your agent](https://earshot.tv/#connect-agent) · [Remote MCP](https://earshot.tv/#remote-mcp)

Menu-bar dictation for macOS, built on [Exact](https://github.com/expo/exact) (Contract UI + Rust, zero Swift). Hold a key, talk, release: Earshot transcribes with Apple speech recognition and pastes at the cursor. Choose the CLI, model and instructions for meeting summaries in Settings › Summaries.

## Run

```sh
bun run build:plugins                 # stage the local catalogs for Mac builds
bun exact.mjs mac --variant dev --run   # build and launch NN Earshot Dev (separate TCC grants)
bun exact.mjs dev --mac --variant dev   # live-reload Contract edits in place
bun exact.mjs test macos                # end-to-end AppKit UI test suite
bun exact.mjs verify                    # light/dark, two widths, accessibility & largest text size
```

First launch: grant Microphone, Accessibility and Input Monitoring from the menu. Allow Speech Recognition when prompted. Earshot requires on-device recognition where supported for your language. Otherwise Apple may process speech online. By default, meeting notes and titles use the Claude Code CLI (`claude`) with your existing login.

Development builds use the `dev` variant (**NN Earshot Dev**, `studio.noisyneighbor.earshot.dev`) so macOS TCC privacy grants and settings stay separate from an installed release of **NN Earshot** (`studio.noisyneighbor.earshot`), while reading the same notes in `~/Library/Application Support/Earshot`. Automated test and agent runs isolate storage automatically so live notes are never touched.

## Use

- **Hold fn** (configurable): dictate; release to insert.
- **Double-tap fn**: hands-free; press again to finish.
- **Hold fn + ^**: voice command (menu items in the frontmost app, opening apps/URLs, custom workflows).
- **Esc**: cancel.

If fn opens the emoji picker, set System Settings › Keyboard › "Press 🌐 key to" → "Do Nothing".

## Summaries

Open **Settings › Summaries**, choose a provider and a model from the menus, then click **Save**. Use **Refresh Models** after installing models or signing in. The list is a guide, and account access may vary. **Other model…** accepts a model ID that is missing from the menu. Earshot uses those settings for new summaries, including when you regenerate notes. It sends the transcript, meeting details and vocabulary to the selected CLI. Choose a tool and provider you trust with that data. A CLI running on your Mac may still send data to an online service.

| CLI | Model |
| --- | --- |
| Claude Code | Defaults to `claude-opus-5-5`. Choose a Claude Code alias or specify another ID. |
| Codex | Choose from the local Codex model cache or use the provider default. Earshot runs an ephemeral, read-only session without loading the user’s Codex configuration. |
| Gemini CLI | Choose from the CLI model list or use the provider default. |
| Ollama | Choose an installed model from `ollama list`. |
| Custom | Enter the executable name or absolute path. Without arguments, Earshot passes `--model MODEL` if you specify a model. Executables named `claude`, `codex`, `gemini` or `ollama` use the corresponding preset unless you provide arguments. |

Install and sign in to the CLI first. If Earshot can't find a tool that's available in Terminal, use **Custom** and enter its full executable path. The executable must run noninteractively and return UTF-8 Markdown on stdout. Earshot waits up to five minutes.

For a custom invocation, put **one argument per line** in **Advanced arguments**. For example, to run `my-cli generate -m MODEL`, enter `my-cli` in **Executable**, set **Model**, and enter these lines in **Advanced arguments**.

```text
generate
-m
{model}
```

Arguments are literal. Earshot starts the executable directly, without shell expansion. It sends the full prompt on stdin unless an argument contains `{prompt}`. That placeholder puts the prompt and transcript in the process list and can exceed the system’s argument length limit. Keep credentials in your CLI’s login system.

Under **Summary prompt**, click **Customize…** to edit instructions. The custom prompt replaces the default instructions for both meetings and voice notes. For example, try “Start with the decision, then list risks and owners. Omit small talk.” Earshot appends the source material and asks for a Markdown title and checkboxes for action items. Choose **Use Default** and **Save** to return to separate meeting and voice note prompts.

## Use your notes from any agent

Earshot ships an MCP server, `earshot-mcp`, inside the app. Agents (Claude Code, Codex, Cursor, VS Code, Claude Desktop, …) can search your meeting notes, transcripts, action items and dictations. The local stdio server reads notes from `~/Library/Application Support/Earshot`. Agents can also save voice command proposals there. Review and approve them in Settings before use.

Choose one local connection per client. [Claude Code and Codex plugins](#claude-code-and-codex-plugins) add four skills alongside MCP. [Local MCP](#local-mcp-over-stdio) also works with Claude Desktop, Cursor and VS Code. For cloud agents and other computers, see [Remote MCP over HTTP](#remote-mcp-over-http).

### Claude Code and Codex plugins

Move NN Earshot to `/Applications` and install the corresponding CLI. If you already use MCP Only, remove the direct registration before switching. Install from GitHub with the command for your client, then start a new session.

**Claude Code**

```sh
claude plugin marketplace add noisyneighborstudio/earshot && claude plugin install earshot@noisyneighbor-earshot
```

**Codex**

```sh
codex plugin marketplace add noisyneighborstudio/earshot && codex plugin add earshot@noisyneighbor-earshot
```

For the bundled offline marketplace, choose **Settings → Agents → Install Plugin** in Earshot. **Remove Plugin** leaves the catalog registered. The [plugin README](plugins/earshot/README.md) covers the offline ZIP and removal. Use one marketplace source per client.

| Skill | Example |
| --- | --- |
| `meeting-prep` | Brief me before my next meeting with Maya. |
| `follow-up` | Draft a follow-up from yesterday’s design review. |
| `action-items` | What commitments did I make this week? |
| `find-notes` | When did we decide to move the launch? |

The skills use the existing MCP server and follow the client’s normal permissions. The client may share retrieved content with its provider. Review proposed actions and drafts before acting on them.

### Local MCP over stdio

Move NN Earshot to Applications, then open **Settings → Agents**. Choose **MCP Only** for Claude Code or Codex, or **Install** for other clients. Claude Desktop opens the bundled extension for confirmation. Cursor and VS Code open native installation links. You can also download the signed Claude Desktop extension or open the editor links on the website.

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

### Remote MCP over HTTP

Use the built-in `earshot.tv` tunnel with a client that supports Streamable HTTP and OAuth 2.1 with PKCE. Earshot makes an outbound connection to the relay. Keep the Mac awake, online and running Earshot. Requests and results pass through the relay to the connected agent.

1. In **NN Earshot → Settings → Agents → Remote MCP (Cloud Agents)**, leave **Use custom domain / self-hosted tunnel** off. Turn on **Enable Remote MCP**. Earshot assigns a subdomain automatically. To choose a different name, enter it in **Subdomain** and click **Update**.
2. Wait for **Connected** and click **Copy URL**. In the agent, add a remote MCP server named Earshot, select **Streamable HTTP** and paste the full HTTPS endpoint, including `/mcp`. Its format is `https://<subdomain>.earshot.tv/mcp`. If you change the subdomain later, update the client URL too.
3. Start the client’s OAuth connection. Check the requesting agent on the Earshot authorization page, enter the **Access Code** from Settings and click **Authorize**. Keep the code out of the URL, chat and configuration files.
4. Ask the agent to list your open action items. If it cannot connect, check that the tunnel still says **Connected** and the client uses the copied endpoint. **Revoke All** invalidates authorized tokens. Turn off **Enable Remote MCP** to close the tunnel.

**Personalized setup.** On the website choose your agent and paste the copied URL into **Through the tunnel**. The page builds the configuration locally for a managed `https://<subdomain>.earshot.tv/mcp` endpoint. Cursor and VS Code get install links. Claude Code and Codex get copyable HTTP commands. For Claude Desktop or Claude on the web, add a custom web connector with the URL and use OAuth. For a self-hosted endpoint, use your client’s manual URL setup. Never enter your Access Code into the website.

**Terminal alternative.** To run the built-in tunnel without the app managing it, turn off Remote MCP in Settings and run the bundled helper on the Mac:

```sh
"/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp" --tunnel
```

Keep that process running. Use the MCP endpoint and OAuth access code printed in Terminal for steps 2–4. Stop the helper with Control-C. The separate `--http` option starts an HTTP listener for use with your own tunnel or proxy.

### Tools and examples

| Tool | What it does |
|---|---|
| `search_notes` | Ranked search over titles, people, notes, action items and transcripts. Keyword ranking (BM25) is fused with on-device NaturalLanguage sentence embeddings. Filters: date range, kind, participant, platform, folder, starred, status |
| `list_meetings` | Newest first, with the same filters and paging |
| `get_meeting` | Notes markdown and metadata. The transcript is optional and paged, with speakers and timestamps |
| `list_action_items` | Open, done or all, filtered by owner, participant, meeting or date |
| `search_dictations` | Dictation history, filtered by text, app or date |
| `list_actions` | Voice commands and pending proposals |
| `propose_action` | Save a proposal for approval in Settings → Voice Commands |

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
| macOS transcription (Apple SFSpeechRecognizer) | `data/src/macos_speech.rs` |
| Global hotkey (`CGEventTap` on its own run-loop thread) | `data/src/macos_ffi.rs` |
| Focused app, menu bar & call captions (Accessibility) + paste with clipboard restore | `data/src/macos_ffi.rs`, `data/src/model_dictation.rs`, `data/src/model_audio.rs` |
| System call-audio process tap (`CATapDescription`) & borderless HUD chrome | `data/src/macos_audio_ui.rs` |
| Voice command matching, workflow runner & learning | `data/src/voice_actions.rs`, `data/src/voice_router.rs` |
| Meeting notes, titles, action-item tracking & store | `data/src/model.rs`, `data/src/store.rs`, `data/src/store_ops.rs` |
| Hybrid BM25 + `NLEmbedding` index & stdio MCP server (`earshot-mcp`) | `data/src/notes_index.rs`, `data/src/bin/earshot_mcp.rs` |
| Exact gap analysis & upstreaming roadmap | `UPSTREAMING.md` |

## Landing page

Run `bun run build:site` with Bun, zip and unzip, then serve `dist.site/` on a static host. The build verifies the Mac release ZIP against the Sparkle feed and Ed25519 key, extracts the signed Claude Desktop extension unchanged, and packages the Claude Code and Codex marketplace as `earshot-plugins.zip`. Opening [site/index.html](site/index.html) directly previews the page without generated downloads. To test both plugin installations and removals in temporary CLI profiles, run `scripts/test-plugins.sh` after building the site.

### Deploy earshot.tv

Run `bun run deploy:site` with Wrangler authenticated to the Earshot account after the new Sparkle feed is live. This refreshes the versioned app links and signed extension, then deploys the site and relay together. The Worker handles tenant subdomains, `/health` and tunnel APIs before serving static assets on the apex and www. Check `https://earshot.tv/health` and the download links after deployment.

## Releases

Every push to `main` runs `.github/workflows/release.yml`: Rust + AppKit Contract tests, then semantic-release. Conventional commits pick the version (`feat:` minor, `fix:` patch, `!` major); a push with no releasable commits publishes nothing. `CFBundleVersion` is the workflow run number, which only increases.

- `scripts/release-prepare.sh` builds the release `earshot-mcp` helper, signs `NN Earshot.mcpb`, stages both plugin catalogs and their shared skills, builds `NN Earshot.app` via `bun exact.mjs mac`, Developer ID-signs, notarizes and staples it when the notary secrets exist, and zips it.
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
