# Earshot

[Download Earshot](https://earshot.tv/) · [Connect your agent](https://earshot.tv/#connect-agent) · [Remote MCP](https://earshot.tv/#remote-mcp)

Menu-bar dictation for macOS, built on [Exact](https://github.com/expo/exact) (Contract UI and Rust). Hold a key, talk, release: Earshot transcribes with Apple speech recognition and pastes at the cursor. Choose the CLI, model and instructions for meeting summaries in Settings › Summaries.

## Install and try Earshot

The Mac download requires Apple silicon and macOS 14 or later. For a source build, see [Development](#development).

1. [Download Earshot](https://earshot.tv/). In Finder, expand the ZIP if your browser hasn’t already. Drag **NN Earshot.app** into **Applications** and open it from there. If Earshot reports a temporary location, quit it and repeat the move in Finder.
2. Allow Speech Recognition. Click the microphone in the menu bar and choose **Open**. In **System Settings → Privacy & Security**, grant Accessibility for paste and app control, and Input Monitoring for global shortcuts. Reopen Earshot if macOS asks.
3. Choose **Record Note** and allow Microphone access. If Earshot wasn’t listed in Microphone settings, this is what triggers the request. Speak a short sentence and check that words appear. Stop and start a fresh note if you had to change permissions.
4. If the transcript stays blank even with “Speech model ready,” turn on **System Settings → Keyboard → Dictation**, then start a new recording. Check that the selected microphone is receiving sound.

Dictation uses Apple speech recognition. Earshot requests on-device recognition when supported for the selected language. Otherwise Apple may process speech online. Automatic summaries need a [configured CLI](#summaries). The default is Claude Code with its own sign-in.

## Use

- **Hold fn** (configurable): dictate; release to insert.
- **Double-tap fn**: hands-free; press again to finish.
- **Hold fn + Control (⌃)**: voice command (menu items in the frontmost app, opening apps/URLs, custom workflows).
- **Create a voice command.** Hold fn + Control and say “Add a command to open Notes when I say I have an idea.” You can also say “Could you make a command that opens Notes whenever I say I have an idea?” or simply “When I say I have an idea, open Notes.” Release to save it without opening Notes. Hold fn + Control again and say “I have an idea” to open Notes. Earshot matches the action locally. Use **Undo** on the confirmation or edit the phrase in **Settings → Voice Commands**.
- **Esc** cancels an active dictation.
- **Record Note** captures a voice note. **Record Meeting** captures a detected call. Choose **Stop & Write Notes** in Earshot or **Stop** on the floating pill. The Mac may request system audio recording permission for calls. Tell participants before recording.

Choose a microphone in **Settings → General → Microphone** for dictation, voice notes and meetings. **System Default** follows the Mac’s input setting. If a chosen microphone is unavailable when you start, Earshot uses the system default for that session and remembers your choice for next time.

When fn is your hotkey and also opens the emoji picker, Home offers **Turn off**. This sets the Globe key to **Do Nothing** for all Mac apps. You can still use fn + E for emoji. To restore the shortcut, turn on **Settings → General → Show emoji picker on fn press**. If fn is assigned to Dictation or input switching, choose **Do Nothing** under **System Settings → Keyboard → Press 🌐 key to**.

## Ask Earshot (development preview)

Open **Ask Earshot** in the tray or press **Option-Shift-Space** while the intended window is frontmost. Type a command and press Return, or choose **Mic** and then **Finish**. The bar's mic requires on-device Apple speech recognition. The existing dictation shortcut still uses the speech settings described above. Type while a meeting is recording.

- Start in **Settings → Voice Commands → Practice** to try a command without desktop input. Choose **Test shortcut** and press the displayed shortcut within 15 seconds. Try “point to Search”, then “type Hello”. **Allow once** updates only the practice field. **Stop** cancels the pending edit and **Done** clears the sample.
- In Safari try “find on page”, then open the bar again and enter “type Hello, 世界!”. Try “scroll down” and “a little more” within 15 seconds. Use **Guide** with an empty field to browse, or type a word and select **Guide** to filter.
- Use **Option-Down** to page through a long review. On the last page, press **Option-Return** to allow that step once. A review expires after 20 seconds. Choose **Ask for every input** to review even navigation. Escape stops a session and a second Escape hides the bar. The tray's **Stop command** is separate from stopping a meeting. Stop cannot undo a dispatched input or retract a request already sent. If macOS interrupts input monitoring, reopen the bar to start a fresh command.
- Use **Settings** on the bar to enable optional groups independently. The shortcut menu also offers **Option-Shift-K**. Use the left Option key if right Option is your dictation shortcut.
- “List commands” shows saved names. “Preview command NAME”, “edit command NAME”, “duplicate command NAME” and “delete command NAME” open a preview or editor. Run a workflow by its saved phrase. A duplicate needs a new phrase. Deletion requires confirmation. Unknown step kinds stay outside the editable list.
- For a saved search, put **Wait for control** before **Type**. Earshot retains the matching field through short waits and outlines it for review. If the field changes, reopen the bar and start again.
- A saved Shortcut step shows its name and identifier for approval. Earshot checks both again before starting it. Duplicate names block the step. The Shortcut’s contents can change under the same identifier, so review its actions in Shortcuts before approving it. Stop ends Earshot’s wait and cannot undo actions that already started.

**Optional groups start off.** Control targeting uses Accessibility labels and bounds. Try “show numbers” and then “click two” within 20 seconds. “Point to Search” only highlights. A click at the pointer also requires a verifiable, named control. Use the app directly if Earshot cannot identify it.

Local capture requires Screen Recording permission. “Copy window” and “copy display” replace the clipboard after review. The display must contain the whole focused window. “Copy region 0 0 320 200” uses x, y, width and height in window pixels. “Record window 5 seconds” saves a silent MP4 in Movies. Clips require macOS 15 or later and accept 1–15 seconds. Earshot keeps the capture source fixed through review. Reopen the bar if you move or resize the window. Stop discards the pending clip. Earshot checks that the finished file has video and no audio before moving it to Movies.

### Offline commands and languages

Select **Offline commands** in the bar’s Settings menu to block all Ask Earshot model requests, including loopback, discovery and tests. This also blocks the URL and Shortcut steps. The bar mic always requires on-device recognition. Type if it is unavailable. Use the bar for offline speech because the original command chord starts in ordinary dictation. This setting leaves dictation, meetings, summaries, MCP and networking in other apps unchanged. It does not isolate applications that respond to desktop input.

With **Local capture** enabled, use `/read window` to recognize text from the focused window on this Mac. Review the capture request before proceeding. The preview stays in memory and the result is display-only. Fast recognition has been tested on synthetic English text. Expect errors on small type and other scripts.

**Settings → Languages** has independent choices for bar controls, the bar mic, command phrases and assistant replies. Available pilots include English, Korean, Simplified Chinese and Traditional Chinese. English commands and all Stop phrases remain available. Numbered choices accept 1–48. The pilots cover bar controls, command group switches, language and assistant setup, listening prompts, the silent recording countdown and Live mic and window indicators. Command phrases are partial. Action reviews and some status messages remain in English. Translations await native review.

### Downloadable model pilot on Apple silicon

This optional development path requires trusted local builds of [whisper.cpp](https://github.com/ggml-org/whisper.cpp) or [llama.cpp](https://github.com/ggml-org/llama.cpp) in `/opt/homebrew/bin`. Nothing downloads on launch. With power connected, run the relevant installer from this checkout. The installer checks architecture, memory, disk space, file size and pinned SHA-256 digests. Use Ctrl-C to interrupt and repeat to resume. Replace `install` with `status` or `remove` to verify or delete the corresponding files.

| Install command | Model files | Required executable |
| --- | --- | --- |
| `python3 scripts/command-models.py install speech` | [Multilingual Whisper base](https://huggingface.co/ggerganov/whisper.cpp) · 148 MB · MIT | `whisper-cli` |
| `python3 scripts/command-models.py install vision` | [SmolVLM 256M and projector](https://huggingface.co/ggml-org/SmolVLM-256M-Instruct-GGUF) · 279 MB · Apache-2.0 | `llama-mtmd-cli` |

Enable **Local model pilot** in the bar. Use `/whisper` for five seconds of speech from the default mic. Check the editable transcript before pressing Run. With **Local capture** enabled, use `/describe window` to get a local description. It cannot act. Escape cancels either command. Both helpers run with networking and file writes denied. Earshot passes input through a private file descriptor unlinked before writing. Model accuracy and startup speed vary. Use `scripts/qualify-command-models.sh` after installing both to check synthetic examples.

### Local meeting drafts

Enable **Meeting drafts** on the bar and enter `/meetings` or `/meetings SEARCH` to list matching meetings with notes. Focus the intended editor, reopen the bar and enter `/draft ID` using the displayed eight-character ID. Review the app and exact text before insertion. Earshot uses only unchecked items assigned to “Me” in that meeting. The command inserts a single line as literal text, without pressing Return, invoking a provider or sending a message. The destination app can still sync or publish edits, so choose a private editor.

### Optional text assistant

Enable **Text assistant** in the bar’s Settings menu. Use **Assistant setup** to save provider-specific instructions in preferences and a remote API key in the macOS Keychain. Leave the key blank to keep it, or use **Remove settings** to delete the key and instructions for that destination. Use the provider’s API key only in the secure field. Keep secrets out of instructions and questions.

- Local presets use loopback. Choose `ollama` (11434), `lmstudio` (1234), `vllm` (8000) or `monstarx` (8080). A local server may forward data. Check its configuration before asking a question.
- HTTPS presets are `openai`, `google`, `openrouter`, `vercel`, `deepseek`, `trustedrouter` and `azure-RESOURCE`. Replace RESOURCE with your lowercase Azure resource name. Use a deployment name for Azure. Requests may incur charges. Earshot shows the destination for each request and never switches providers automatically.
- Try `/models ollama`, then `/test ollama MODEL text` with a model ID from the list. Replace `text` with `tool`, `image` or `stream` to test one capability with a synthetic request. The tool test checks for a simulated call. The image test uses a blue square. Model discovery and individual tests may be unavailable for some deployments.
- Use `/ask ollama MODEL QUESTION` or substitute another preset. Use **Reply** to continue without inspecting the desktop, or enter `/follow QUESTION` from the bar. Respond to numbered clarifications with `/choose N`. Up to four prior text exchanges stay in memory. Stop, Close, setup, a fresh request or switching providers clears them. Questions include the configured instructions. No meeting, summary, screen or clipboard contents are attached.
- Only `/suggest PROVIDER MODEL REQUEST` allows a proposal. Each key needs a separate physical approval for the target app. Earshot accepts “find on page” in recognized browsers or “page up”, “page down”, “top” and “bottom”. A sequence can contain two to four scrolling commands. It requires an accessible vertical scrollbar. Earshot checks the direction and waits for the position to settle after every key. For “top” and “bottom” it also checks the endpoint. A missing or uncertain result ends the sequence without retrying. Replies and clarification choices never run through command matching.

### Read-only screen assistance

Enable **Screen assistance** separately from **Text assistant**. Choose one of two requests. Each starts a new conversation. Follow-ups use the previous questions and model replies. They omit the original image and control list, though a reply can quote their contents.

- To explain a window, also enable **Local capture**. Verify the exact provider and model with `/test PROVIDER MODEL image`, then use **Retry** and `/explain PROVIDER MODEL window QUESTION`. For a crop, replace `window` with `0,0,640,480` in window pixels. Approve local capture, inspect the preview, then approve sharing that PNG and question. Stop clears the model check. No clipboard or file is used.
- To locate a control, also enable **Control targeting**. Use `/locate PROVIDER MODEL QUESTION` and review the list before sharing labels and your question. The model can suggest an outline on one of the listed controls. Earshot rechecks the control locally. This path shares no pixels and cannot click, type or create a numbered selection.

### Live conversation pilot

This experimental option starts off. It requires an OpenAI API key saved under `openai` in **Assistant setup**, microphone access, and **Offline commands** turned off. Requests can incur charges. No provider account was used to qualify this build.

1. Enable **Live conversation** and enter `/live openai`. Review the destination before authorizing the microphone. The pilot uses the default input device, so verify the input in macOS first. Avoid virtual or mixed inputs that contain other people’s audio. Never use Live during calls. Earshot blocks Live during recording and stops it if its call detector detects a call.
2. To also send a single window every five seconds, enable **Screen assistance** and **Local capture**. Start with `/live openai window` from that window. Review the preview and approve the ongoing window updates before authorizing the mic. Later updates can include any new content visible in that window.
3. The bar shows the recipient, mic and window states, time left, and frame count. **Mute** silences outgoing audio while the mic stays open. **Stop sharing** ends window updates for the rest of that session. Each session lasts at most 45 seconds within the original command deadline. Responses are text only and cannot run commands.
4. Press **Stop** or Escape to end Live. Opening Settings, locking or sleeping the Mac, and disconnecting also end the session. Start again explicitly to reconnect.

See the [implementation and release checks](plans/computer-control-status.md) before testing on a real desktop.

## Summaries

Open **Settings › Summaries**, choose a provider and a model from the menus, then click **Save**. Use **Refresh Models** after installing models or signing in. The list is a guide, and account access may vary. **Other model…** accepts a model ID that is missing from the menu. Earshot uses those settings for new summaries, including when you regenerate notes. It sends the transcript, meeting details and vocabulary to the selected CLI. Choose a tool and provider you trust with that data. A CLI running on your Mac may still send data to an online service.

| CLI | Model |
| --- | --- |
| Claude Code | Defaults to `claude-opus-5-5`. Choose a Claude Code alias or specify another ID. |
| Codex | Choose from the local Codex model cache or use the provider default. Earshot runs an ephemeral, read-only session without loading the user’s Codex configuration. |
| Gemini CLI | Choose from the CLI model list or use the provider default. |
| Ollama | Choose an installed model from `ollama list`. |
| Custom | Enter the executable name or absolute path. Without arguments, Earshot passes `--model MODEL` if you specify a model. Executables named `claude`, `codex`, `gemini` or `ollama` use the corresponding preset unless you provide arguments. |

Install the CLI first and sign in if it requires an account. For Ollama, start the service and install a model first. If Earshot can't find a tool that's available in Terminal, use **Custom** and enter its full executable path. The executable must run noninteractively and return UTF-8 Markdown on stdout. Earshot waits up to five minutes.

For a custom invocation, put **one argument per line** in **Advanced arguments**. For example, to run `my-cli generate -m MODEL`, enter `my-cli` in **Executable**, set **Model**, and enter these lines in **Advanced arguments**.

```text
generate
-m
{model}
```

Arguments are literal. Earshot starts the executable directly, without shell expansion. For custom arguments, it sends the full prompt on stdin unless an argument contains `{prompt}`. That placeholder puts the prompt and transcript in the process list and can exceed the system’s argument length limit. Keep credentials in your CLI’s login system.

Under **Summary prompt**, click **Customize…** to edit instructions. The custom prompt replaces the default instructions for both meetings and voice notes. For example, try “Start with the decision, then list risks and owners. Omit small talk.” Earshot appends the source material and asks for a Markdown title and checkboxes for action items. Choose **Use Default** and **Save** to return to separate meeting and voice note prompts.

## Use your notes from any agent

Open **NN Earshot → Settings → Agents**. Choose **Connect** beside your client. Local setup does not enable remote access.

| Client | Next step |
|---|---|
| Claude Code or Codex | **Connect** installs MCP and the meeting skills. For direct registration, expand **Advanced** and choose **MCP Only** beside your client. |
| ChatGPT desktop in Work mode | Connect Codex, restart ChatGPT, then select **Work → Plugins → Earshot** in a new chat. |
| Claude Desktop, Cursor or VS Code | Confirm installation in the client. |
| Claude Web or another remote client | Follow [Remote MCP over HTTP](#remote-mcp-over-http). |

In 0.16.1, use **Install Plugin** for Codex or Claude Code and **Install** for other local clients.

Start a new client session after installation. If Earshot isn’t listed, restart the client and use **Check Again** in Earshot. The signed Claude Desktop extension requires Earshot 0.16.1 or later for the ZIP compatibility fix. If Claude reports “Invalid comment length,” update Earshot or [download the corrected extension](https://earshot.tv/NN-Earshot.mcpb).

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

For the bundled offline marketplace, choose **Connect** in Settings → Agents. **Disconnect** leaves the catalog registered. The [plugin README](plugins/earshot/README.md) covers the offline ZIP and removal. Use one marketplace source per client.

| Skill | Example |
| --- | --- |
| `meeting-prep` | Brief me before my next meeting with Maya. |
| `follow-up` | Draft a follow-up from yesterday’s design review. |
| `action-items` | What commitments did I make this week? |
| `find-notes` | When did we decide to move the launch? |

The skills use the existing MCP server and follow the client’s normal permissions. The client may share retrieved content with its provider. Review proposed actions and drafts before acting on them.

### Local MCP over stdio

Use the client buttons above or configure the server by hand. A direct MCP connection exposes the tools without adding the plugin skills. In Claude Desktop, confirm both the extension preview and installation prompt. For Cursor and VS Code, review the server command in the editor before approving it.

**By hand** (the helper is at `/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp`):

| Agent | Install |
|---|---|
| Claude Code | `claude mcp add --scope user earshot -- "/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp"` |
| Codex | `codex mcp add earshot -- "/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp"` |
| Cursor | Use the [Cursor install link](https://earshot.tv/#connect-agent) or merge the JSON below into `~/.cursor/mcp.json` |
| VS Code | Choose VS Code in the [agent installer](https://earshot.tv/#connect-agent) or use **MCP: Add Server…** and enter the helper path above as the stdio command. |
| Claude Desktop | Open the [signed extension](https://earshot.tv/NN-Earshot.mcpb) and confirm. Alternatively, merge the JSON below into `~/Library/Application Support/Claude/claude_desktop_config.json` and restart Claude. |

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

1. **Start the tunnel.** In **Settings → Agents**, choose **Connect** beside **Claude Web** or **Other cloud agent**. Earshot prepares the tunnel. For Claude Web, Earshot tries to register the connector through a compatible, signed-in Claude CLI. If that succeeds, choose Earshot in [Connectors](https://claude.ai/customize/connectors), sign in and skip to step 3.
2. **Add the server manually if needed.** Earshot copies the URL. Select Streamable HTTP and paste the complete URL, including `/mcp`. For Claude Web, add a custom web connector named Earshot in Connectors. Choose OAuth and automatic registration (DCR) if asked. For Codex, run `codex mcp add earshot-remote --url https://YOUR-SUBDOMAIN.earshot.tv/mcp` with your copied URL. If sign-in doesn’t start, run `codex mcp login earshot-remote`.
3. **Approve access.** Click **Copy Approval Code** in Earshot. On Earshot’s authorization page, check the client name, paste the code and click **Authorize**. Never put the code in chat or in the URL.
4. **Check the result.** **Test Connection** checks the endpoint. Ask the client for your open action items to confirm it can read your notes.

**Disconnect** revokes that cloud client’s grants. **Turn Off Cloud Access** pauses remote access for everyone and preserves grants. Find **Revoke All** and manual tunnel controls under **Advanced**.

**Using 0.16.1?** In **Settings → Agents → Remote MCP (Cloud Agents)**, turn on **Enable Remote MCP**. Wait for **Connected**, click **Copy URL** and follow steps 2–4 using the **Access Code** from Settings. The tunnel status alone does not confirm authorization.

**Personalized setup.** On the [website](https://earshot.tv/#connect-agent), expand **Manual setup and plugin downloads** if present. Choose your agent and paste the URL into **Through the tunnel**. The page builds the configuration locally for a managed `https://<subdomain>.earshot.tv/mcp` endpoint. Cursor and VS Code get install links. Claude Code and Codex get copyable HTTP commands. For a self-hosted endpoint, use your client’s manual URL setup.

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

## Development

Earshot uses Exact 3 from [expo/exact](https://github.com/expo/exact), pinned in `exact.rev`. On a Mac with Xcode, rustup and Bun (CI uses 1.4.2), run these commands from the repository root.

```sh
bun install --frozen-lockfile
bun run setup
bun run verify
bun run build
python3 scripts/test-mac.py
open "dist/NN Earshot Dev.app"
```

Setup extracts the pinned source into `.exact/upstream` and builds its CLI with the upstream Rust toolchain. To use a local Git repository containing that revision, run `EXACT=/path/to/exact bun run setup`. The repository can be on another branch. To change pins, move the old SDK directory aside and run setup again.

`scripts/exact3.sh` runs the pinned CLI. For example, `scripts/exact3.sh check macos` checks the UI and `scripts/exact3.sh test` runs the Contract scenarios with an isolated, in-memory Rust carrier. Verification also builds the MCP helper and runs the Rust tests. The native smoke test verifies the packaged app’s signature, then launches a temporary copy with a separate library and bundle ID. This keeps macOS from saving the test’s hidden menu-bar setting for Earshot Dev. The old generated Exact 2 launcher and its commands do not apply to this build.

The revision from [Exact PR #5560](https://github.com/expo/exact/pull/5560) includes native build caching. Run `scripts/exact3.sh dev macos --once` to build the development host without launching it. Then run `scripts/exact3.sh why macos/publication --json` and inspect `result.why.build.native_cache`. Earshot needs a dedicated host for its Rust store. A shared scope and matching `core_slot` values across runs indicate reuse of the same Core build directory. Each checkout uses its own SDK by default.

Exact now anchors and resizes the tray popover directly. When updating Exact, check the tray with the main window closed and verify that starting and stopping a recording keeps the footer visible.

The development app has its own bundle ID and privacy grants. It **shares settings, notes and history** with the release in `~/Library/Application Support/Earshot`. For an isolated launch, use `open -n --env EARSHOT_DATA_DIR="$PWD/.exact/dev-data" "dist/NN Earshot Dev.app"`. The build adds microphone, audio capture and speech usage descriptions, the MCP helper, the Claude extension and plugin catalogs to the upstream host. Launch the packaged app in `dist` so these resources are present. Only release builds embed Sparkle.

The wrapper also applies `scripts/exact-inline-text.patch` so a paragraph can contain a variable number of styled text runs. Earshot uses Exact’s Markdown parser to keep inline emphasis when displaying meeting notes. When updating Exact, check the populated meeting’s **Rollout plan** heading and **Canary:** label. Only the label should be bold in that bullet.

### Local test call

Run `bun run test:call` on macOS and open [the test call](http://127.0.0.1:47321/) in Safari. The server listens only on this Mac. Set `CALL_PORT` to choose another port.

1. Open the Earshot build you want to test. Use headphones to keep the other voice out of your microphone.
2. Choose **Join call**, allow microphone access and keep the tab in front. Wait for Earshot to detect the meeting and start recording before choosing **Start script**.
3. Answer Sam’s prompts. The page advances when you pause or you can choose **Next prompt**. Talk over the fourth prompt and continue past 45 seconds to test recognition rollover.
4. Choose **End call** and stop Earshot if needed. Compare the script with **Others** and check for your answers under **Me**. The meters show browser audio levels only.

The server generates speech with macOS `say`. The page uses microphone levels for turn-taking without sending or saving your voice. Earshot handles transcription and summaries according to its settings. Stop the server with Control-C.

To test both recognizers without opening the microphone, build the development app as above. The following macOS test plays one quiet clip through `afplay` and feeds a different synthetic voice into the mic recognition path. It checks for “count” on the call, “Baltimore” on the mic, and no mic restarts. Set `EARSHOT_TEST_HELPER` to test a specific packaged helper.

```sh
mkdir -p .exact
say -v Samantha --file-format=WAVE --data-format=LEI16@22050 -o .exact/sam-test.wav \
  "Let's try talking at the same time. Count from one to five while I list our stops. Maple Street, Cedar Park, Ocean Avenue, and the ferry terminal."
say -v Daniel --file-format=WAVE --data-format=LEI16@22050 -o .exact/local-test.wav \
  "My answer is Baltimore. I want to see the harbor in Baltimore."
EARSHOT_TEST_AUDIO="$PWD/.exact/sam-test.wav" EARSHOT_TEST_MIC="$PWD/.exact/local-test.wav" \
  EARSHOT_TEST_HELPER="$PWD/dist/NN Earshot Dev.app/Contents/Helpers/mcp/earshot-mcp" scripts/exact3.sh cargo test --lib transcribes_two_voices -- --ignored
```

For a 50-second conversation spanning the recognition rollover, run the following test. It checks 18 saved turns for speaker order, expected words and increasing timestamps. For a shorter six-turn run, set both cycle counts to 1.

```sh
python3 scripts/test-call/fixtures.py --cycles 3
EARSHOT_TEST_AUDIO="$PWD/.exact/turn-call.wav" EARSHOT_TEST_MIC="$PWD/.exact/turn-mic.wav" EARSHOT_TEST_TURNS=3 \
  EARSHOT_TEST_HELPER="$PWD/dist/NN Earshot Dev.app/Contents/Helpers/mcp/earshot-mcp" scripts/exact3.sh cargo test --lib transcribes_two_voices -- --ignored
```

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

The **Website** workflow builds the site and runs a Wrangler dry run on pull requests that change the site, relay, site build scripts, packaged plugins or the workflow itself. Pushes to `main` touching those paths deploy the site and relay together, then check the homepage and `/health`. Only the production deploy step receives the repository’s `CLOUDFLARE_API_TOKEN`. It needs permission to publish Workers and manage routes for earshot.tv in addition to the R2 access used by the Mac release.

The site uses the latest signed download available in the public Sparkle feed at build time. To refresh links after a later Mac release or retry a deployment, run **Actions → Website → Run workflow** on `main`. Production runs always check out the latest `main`. For a local deployment, run `bun run deploy:site` with Wrangler authenticated to the Earshot account.

## Releases

Every push to `main` runs `.github/workflows/release.yml`: Rust tests, Contract scenarios and a native smoke test, then semantic-release. Conventional commits pick the version (`feat:` minor, `fix:` patch, `BREAKING CHANGE:` footer major); a push with no releasable commits publishes nothing. `CFBundleVersion` is the workflow run number, which only increases.

- `scripts/release-prepare.sh` builds the release `earshot-mcp` helper, signs `NN Earshot.mcpb`, stages both plugin catalogs and their shared skills, builds `NN Earshot.app` via `scripts/build-mac.sh`, Developer ID-signs, notarizes and staples it when the notary secrets exist, and zips it.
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
