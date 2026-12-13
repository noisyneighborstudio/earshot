// Stage only the published plugin files, never local agent configuration.
import { cp, mkdir, rm } from 'node:fs/promises'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
export async function stagePlugins(destination) {
  const files = [
    '.agents/plugins/marketplace.json',
    '.claude-plugin/marketplace.json',
    'plugins/earshot/.claude-plugin/plugin.json',
    'plugins/earshot/.codex-plugin/plugin.json',
    'plugins/earshot/.mcp.json',
    'plugins/earshot/assets/icon.png',
    'plugins/earshot/README.md',
    ...['action-items', 'find-notes', 'follow-up', 'meeting-prep'].map(
      (name) => `plugins/earshot/skills/${name}/SKILL.md`,
    ),
  ]
  for (const path of files) await cp(resolve(root, path), resolve(destination, path))
  await cp(resolve(root, 'plugins/earshot/README.md'), resolve(destination, 'README.md'))
}

if (import.meta.main) {
  const target = resolve(root, 'bundle-resources/agent-plugins')
  await rm(target, { recursive: true, force: true })
  await mkdir(target, { recursive: true })
  await stagePlugins(target)
}
