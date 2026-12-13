#!/bin/bash
# Smoke-test the distributed catalog with isolated CLI settings and caches.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=dist.site/earshot-plugins.zip
[[ -f $archive ]] || { echo 'Run bun run build:site first.' >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
unzip -q "$archive" -d "$tmp"
cd "$tmp"
export HOME="$tmp/home" CLAUDE_CONFIG_DIR="$tmp/claude" CODEX_HOME="$tmp/codex" CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
mkdir -p "$HOME" "$CLAUDE_CONFIG_DIR" "$CODEX_HOME"
catalog="$tmp/Earshot Plugins"
id=earshot@noisyneighbor-earshot
claude plugin validate "$catalog/.claude-plugin/marketplace.json" --strict
claude plugin validate "$catalog/plugins/earshot" --strict
claude plugin marketplace add "$catalog"
claude plugin install "$id"
codex plugin marketplace add "$catalog"
codex plugin add "$id"
claude plugin list --json >claude.json
codex mcp list --json >codex.json
bun -e '
const expected = "/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp"
const claude = (await Bun.file("claude.json").json()).find(p=>p.id==="earshot@noisyneighbor-earshot")
const codex = (await Bun.file("codex.json").json()).find(p=>p.name==="earshot")
if (!claude?.enabled || claude.mcpServers?.earshot?.command !== expected ||
    !codex?.enabled || codex.transport?.command !== expected) throw Error("Missing Earshot MCP registration")
'
for root in "$CLAUDE_CONFIG_DIR" "$CODEX_HOME"; do
  for skill in meeting-prep follow-up action-items find-notes; do
    test -f "$root"/plugins/cache/noisyneighbor-earshot/earshot/*/skills/"$skill"/SKILL.md
  done
done
claude plugin uninstall "$id" --keep-data
codex plugin remove "$id"
