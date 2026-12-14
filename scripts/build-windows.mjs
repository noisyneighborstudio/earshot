// Build the Exact host and its app-local dependencies as one portable folder.
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { spawnSync } from 'node:child_process'
import { stagePlugins } from './package-plugins.mjs'

if (process.platform !== 'win32') throw new Error('Build on Windows x64 with MSVC and the .NET 10 SDK.')
const out = resolve('dist-windows')
const release = process.argv.includes('--release')
const flags = release ? ['--release'] : []
function run(exe, args, cwd = process.cwd()) {
  const result = spawnSync(exe, args, { cwd, stdio: 'inherit' })
  if (result.error) throw result.error
  if (result.status !== 0) throw new Error(`${exe} exited with ${result.status}`)
}

run(process.execPath, ['exact.mjs', 'windows', ...flags])
run('dotnet', ['publish', 'windows/Earshot.Desktop.csproj', '-c', 'Release', '-o', resolve(out, 'desktop')])
run('cargo', ['build', '--manifest-path', '.exact/shells/Cargo.toml', '-p', 'earshot-data', '--bin', 'earshot-mcp', ...flags])
const helper = resolve(out, 'earshot-mcp.exe')
copyFileSync(resolve(process.env.CARGO_TARGET_DIR || 'target', release ? 'release' : 'debug', 'earshot-mcp.exe'), helper)
const catalog = resolve(out, 'agent-plugins')
await stagePlugins(catalog)
// The CLI registration step writes the final absolute helper path into a
// per-user catalog after extraction, so both clients use the same binary.
for (const file of ['.claude-plugin/marketplace.json', 'plugins/earshot/.codex-plugin/plugin.json', 'plugins/earshot/.claude-plugin/plugin.json']) {
  const path = resolve(catalog, file)
  const content = await Bun.file(path).text()
  writeFileSync(path, content.replace(' on your Mac', ' on Windows').replace(' in /Applications', ' on Windows'))
}
writeFileSync(resolve(catalog, 'plugins/earshot/.mcp.json'), '{}')
const stage = mkdtempSync(resolve(tmpdir(), 'earshot-extension-'))
try {
  const manifest = await Bun.file('extension/manifest.json').json()
  manifest.compatibility.platforms = ['win32']
  manifest.server.entry_point = 'server/earshot-mcp.exe'
  manifest.server.mcp_config.command = '${__dirname}/server/earshot-mcp.exe'
  mkdirSync(resolve(stage, 'server'))
  copyFileSync(helper, resolve(stage, manifest.server.entry_point))
  copyFileSync('assets/app-icon.png', resolve(stage, 'icon.png'))
  writeFileSync(resolve(stage, 'manifest.json'), JSON.stringify(manifest))
  run('tar.exe', ['-a', '-cf', resolve(stage, 'extension.zip'), 'manifest.json', 'icon.png', 'server'], stage)
  copyFileSync(resolve(stage, 'extension.zip'), resolve(out, 'NN Earshot.mcpb'))
} finally {
  rmSync(stage, { recursive: true, force: true })
}
