// Pin the CPU runtimes and model at build time. No first-run downloads and
// no need for the x64 desktop process to emulate inference on Windows ARM.
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync } from 'node:fs'
import { join, resolve } from 'node:path'

const output = resolve(process.argv[2], 'whisper')
const cache = join(import.meta.dir, 'obj', 'whisper')
mkdirSync(cache, { recursive: true })
mkdirSync(output, { recursive: true })

function download(url, expected) {
  const path = join(cache, expected)
  const valid = file => existsSync(file) && createHash('sha256').update(readFileSync(file)).digest('hex') === expected
  if (valid(path)) return path
  const tmp = path + '.' + process.pid
  try {
    execFileSync('curl', ['--proto', '=https', '--proto-redir', '=https', '-fsSL', '--retry', '3', '-o', tmp, url])
    if (!valid(tmp)) throw new Error('Checksum mismatch for ' + url)
    renameSync(tmp, path)
  } finally { rmSync(tmp, { force: true }) }
  return path
}

const model = 'ggml-base.en-q5_1.bin'
copyFileSync(download('https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/' + model,
  '4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f'), join(output, model))
for (const [arch, archive, hash] of [
  ['arm64', 'whisper-bin-win-cpu-arm64.zip', '4e522946827dcbc517d3cd7ee8d6cfe760e8143076924ac8513622694aa3ccfd'],
  ['x64', 'whisper-bin-x64.zip', 'ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b'],
]) {
  const zip = download('https://github.com/ggml-org/whisper.cpp/releases/download/b5907/' + archive, hash)
  const dest = join(output, arch)
  mkdirSync(dest, { recursive: true })
  execFileSync('tar', ['-xf', zip, '-C', dest, '--strip-components', '1',
    'Release/whisper-cli.exe', 'Release/whisper.dll', 'Release/ggml*.dll',
    ...(arch === 'arm64' ? ['Release/libomp140.aarch64.dll'] : [])])
}
cpSync(join(import.meta.dir, 'notices'), join(output, 'notices'), { recursive: true })
