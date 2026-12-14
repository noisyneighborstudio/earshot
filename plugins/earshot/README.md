# Earshot for Claude Code and Codex

The plugin connects to the MCP helper inside `/Applications/NN Earshot.app` on your Mac and adds four meeting skills. Move the app there first. If you previously installed the standalone Earshot MCP server in this client, remove that registration before switching to the plugin to avoid duplicate tools.

## Install

Run the command for your client in Terminal to install from GitHub. Alternatively, use the marketplace bundled with Earshot. In **Settings → Agents**, choose **Connect** beside the client (**Install Plugin** in 0.16.1).

For Claude Code, run:

```sh
claude plugin marketplace add noisyneighborstudio/earshot && claude plugin install earshot@noisyneighbor-earshot
```

For Codex, run:

```sh
codex plugin marketplace add noisyneighborstudio/earshot && codex plugin add earshot@noisyneighbor-earshot
```

Start a fresh session, review any trust prompts, and ask “What are my open Earshot action items?” If the client cannot find the server, check the app location and update the client to a version with plugin support.

For ChatGPT desktop, install the Codex plugin, restart ChatGPT and select **Work → Plugins → Earshot** in a new chat. Claude Desktop uses the separate [signed extension](https://earshot.tv/NN-Earshot.mcpb). Choose **Connect** beside Claude Desktop (**Install** in 0.16.1) and confirm both prompts in Claude.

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

For [remote access](https://earshot.tv/#remote-mcp), open **Settings → Agents** and choose **Connect** beside **Claude Web** or **Other cloud agent**. If prompted, paste the copied URL into your agent as a Streamable HTTP server. Use **Copy Approval Code**, paste the code only on Earshot’s OAuth page and click **Authorize**. Keep Earshot running and your Mac awake and online.

## Remove

Use **Disconnect** (**Remove Plugin** in 0.16.1), or run `claude plugin uninstall earshot@noisyneighbor-earshot --keep-data` or `codex plugin remove earshot@noisyneighbor-earshot`. To unregister the catalog too, run `claude plugin marketplace remove noisyneighbor-earshot` or `codex plugin marketplace remove noisyneighbor-earshot` before deleting the downloaded folder.
