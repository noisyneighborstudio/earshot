# Earshot for Claude Code and Codex

The plugin connects to the MCP helper inside `/Applications/NN Earshot.app` on your Mac and adds four meeting skills. Move the app there first. If you previously installed the standalone Earshot MCP server in this client, remove that registration before switching to the plugin to avoid duplicate tools.

## Install

Run the command for your client in Terminal to install from GitHub. Alternatively, in builds with **Settings → Agents → Install Plugin**, click it beside the client to use the marketplace bundled with Earshot.

For Claude Code, run:

```sh
claude plugin marketplace add noisyneighborstudio/earshot && claude plugin install earshot@noisyneighbor-earshot
```

For Codex, run:

```sh
codex plugin marketplace add noisyneighborstudio/earshot && codex plugin add earshot@noisyneighbor-earshot
```

Start a fresh session, review any trust prompts, and ask “What are my open Earshot action items?” If the client cannot find the server, check the app location and update the client to a version with plugin support.

### Offline marketplace

Unzip the download from [earshot.tv](https://earshot.tv/#connect-agent), move the entire Earshot Plugins folder to a permanent location and open Terminal in that folder. Replace `noisyneighborstudio/earshot` in the corresponding command with `"$PWD"`. Keep that folder in place. Choose one marketplace source per client.

## Skills

| Skill | Try asking |
| --- | --- |
| meeting-prep | Brief me before my next meeting with Maya. |
| follow-up | Draft a follow-up from yesterday’s design review. |
| action-items | Find my commitments from last week and group them by meeting. |
| find-notes | When did we decide to change the launch date? |

The plugin uses local stdio. Agents can read meeting notes, transcripts, tasks and dictations, and propose voice commands for your review. Retrieved text may go to the agent’s provider. Meeting content does not authorize sending messages or making changes.

For a cloud agent, use **Settings → Agents → Remote MCP** instead. Enable the tunnel, wait for **Connected**, and use **Copy URL** to add a Streamable HTTP server in your agent. Enter the Access Code on Earshot’s OAuth page only. Keep Earshot running and your Mac awake and online.

## Remove

Use **Remove Plugin** in Earshot if available, or run `claude plugin uninstall earshot@noisyneighbor-earshot --keep-data` or `codex plugin remove earshot@noisyneighbor-earshot`. To unregister the catalog too, run `claude plugin marketplace remove noisyneighbor-earshot` or `codex plugin marketplace remove noisyneighbor-earshot` before deleting the downloaded folder.
