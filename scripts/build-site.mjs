// Build a static site with download links from the same feed as the Mac app.
// Check the actual ZIP before pointing visitors at it, even on a cached build.
import { createPublicKey, verify } from 'node:crypto'
import { cp, readFile, writeFile, rm, mkdtemp } from 'node:fs/promises'
import { execFileSync } from 'node:child_process'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { stagePlugins } from './package-plugins.mjs'
import { fileURLToPath } from 'node:url'

process.chdir(fileURLToPath(new URL('..', import.meta.url)))
const manifest = JSON.parse(await readFile('app.json', 'utf8'))
const { SUFeedURL, SUPublicEDKey } = JSON.parse(await readFile('scripts/sparkle.json', 'utf8'))

async function get(url) {
  const response = await fetch(url, { redirect: 'error', signal: AbortSignal.timeout(60000) })
  if (!response.ok) throw new Error(`${url} returned ${response.status}`)
  return response
}

const xml = await (await get(SUFeedURL)).text()
const enclosure = xml.match(/<enclosure\s[^>]*>/)?.[0] ?? ''
const version = enclosure.match(/sparkle:shortVersionString="(\d+\.\d+\.\d+)"/)?.[1]
const minimum = xml.match(/<sparkle:minimumSystemVersion>(\d+(?:\.\d+)*)<\//)?.[1]
const url = new URL(`NN-Earshot-${version}.zip`, SUFeedURL)
if (!version || minimum !== manifest.host.macos.minimumOS || !enclosure.includes(` url="${url}"`)) {
  throw new Error('Unexpected release or macOS requirement. Review the appcast and website copy.')
}

const archive = await (await get(url)).arrayBuffer()
const key = createPublicKey({
  key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(SUPublicEDKey, 'base64').toString('base64url') },
  format: 'jwk',
})
const signature = enclosure.match(/sparkle:edSignature="([^"]+)"/)?.[1]
if (
  !signature ||
  !enclosure.includes(` length="${archive.byteLength}"`) ||
  !verify(null, Buffer.from(archive), key, Buffer.from(signature, 'base64'))
) {
  throw new Error('Download size or Sparkle signature mismatch')
}

const page = await readFile('site/index.html', 'utf8')
const html = page.replaceAll(/(?<=NN-Earshot-|v)\d+\.\d+\.\d+/g, version)
if (html.split(`href="${url}"`).length !== 4 || !html.includes(`macOS ${parseFloat(minimum)}+`)) {
  throw new Error('Review the download links and system requirements in site/index.html')
}
await cp('site', 'dist.site', { recursive: true })
// Distribute the original signed Desktop extension from the verified release.
const stage = await mkdtemp(join(tmpdir(), 'earshot-plugins-'))
try {
  const release = join(stage, 'release.zip')
  await writeFile(release, Buffer.from(archive))
  const bundle = execFileSync(
    'unzip',
    ['-p', release, 'NN Earshot.app/Contents/Resources/mcpb/NN Earshot.mcpb'],
    { maxBuffer: 16 * 1024 * 1024 },
  )
  if (!bundle.subarray(-12).equals(Buffer.from('MCPB_SIG_END'))) throw new Error('Missing MCPB signature')
  await writeFile('dist.site/NN-Earshot.mcpb', bundle)
  await stagePlugins(join(stage, 'Earshot Plugins'))
  execFileSync('zip', ['-q', '-r', 'earshot-plugins.zip', 'Earshot Plugins'], { cwd: stage })
  await cp(join(stage, 'earshot-plugins.zip'), resolve('dist.site/earshot-plugins.zip'))
} finally {
  await rm(stage, { recursive: true, force: true })
}
await writeFile('dist.site/index.html', html.replace('data-downloads="pending"', 'data-downloads="ready"'))
console.log(`Built dist.site with verified Earshot ${version} (${archive.byteLength} bytes)`)
