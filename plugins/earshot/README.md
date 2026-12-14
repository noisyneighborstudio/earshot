# Earshot for Claude Code and Codex

The plugin connects to the MCP helper inside `/Applications/NN Earshot.app` on your Mac and adds four meeting skills. Move the app there first. If you previously installed the standalone Earshot MCP server in this client, remove that registration before switching to the plugin to avoid duplicate tools.

## Install

Run the command for your client in Terminal to install from GitHub. Alternatively, use the marketplace bundled with Earshot. In **Settings → Agents**, choose **Install Plugin** beside the client in 0.16.1, or **Connect** in the guided interface.

For Claude Code, run:

```sh
claude plugin marketplace add noisyneighborstudio/earshot && claude plugin install earshot@noisyneighbor-earshot
```

For Codex, run:

```sh
codex plugin marketplace add noisyneighborstudio/earshot && codex plugin add earshot@noisyneighbor-earshot
```

Start a fresh session, review any trust prompts, and ask “What are my open Earshot action items?” If the client cannot find the server, check the app location and update the client to a version with plugin support.

For ChatGPT desktop, install the Codex plugin, restart ChatGPT and select **Work → Plugins → Earshot** in a new chat. Claude Desktop uses the separate [signed extension](https://earshot.tv/NN-Earshot.mcpb). Choose **Install** in Earshot 0.16.1 and confirm both prompts in Claude.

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

For [remote access](https://earshot.tv/#remote-mcp) in 0.16.1, open **Settings → Agents → Remote MCP (Cloud Agents)** and turn on **Enable Remote MCP**. Wait for **Connected**, click **Copy URL** and add it as a Streamable HTTP server in your agent. In the guided interface, use **Connect** beside **Claude Web** or **Other cloud agent** instead. Enter the Access Code only on Earshot’s OAuth page and click **Authorize**. Keep Earshot running and your Mac awake and online.

## Remove

Use **Remove Plugin** in 0.16.1 or **Disconnect** in the guided interface, or run `claude plugin uninstall earshot@noisyneighbor-earshot --keep-data` or `codex plugin remove earshot@noisyneighbor-earshot`. To unregister the catalog too, run `claude plugin marketplace remove noisyneighbor-earshot` or `codex plugin marketplace remove noisyneighbor-earshot` before deleting the downloaded folder.
