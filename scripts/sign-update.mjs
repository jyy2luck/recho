import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { readFile, stat, writeFile } from 'node:fs/promises'

const { TAG, RECHO_UPDATE_SIGNING_KEY } = process.env
if (!/^v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/.test(TAG)) {
  throw new Error('Invalid update tag')
}
if (!RECHO_UPDATE_SIGNING_KEY) throw new Error('Missing Actions secret RECHO_UPDATE_SIGNING_KEY')
const key = createPrivateKey({
  key: Buffer.from(RECHO_UPDATE_SIGNING_KEY, 'base64'),
  format: 'der',
  type: 'pkcs8',
})
const publicKey = (await readFile(new URL('./update-public-key.txt', import.meta.url), 'utf8')).trim()
if (key.asymmetricKeyType !== 'ed25519' ||
    !Buffer.from(createPublicKey(key).export({ format: 'jwk' }).x, 'base64url').equals(Buffer.from(publicKey, 'base64'))) {
  throw new Error('Signing key does not match scripts/update-public-key.txt')
}

const version = TAG.slice(1)
const notes = (await readFile('release-notes.txt', 'utf8')).slice(0, 32_000)
const assets = {}
for (const [kind, name] of Object.entries({
  'windows-installed': `recho-windows-${version}.exe`,
  'windows-portable': `recho-windows-${version}.zip`,
  macos: `recho-macos-${version}.zip`,
})) {
  const path = `dist/${name}`
  const { size } = await stat(path)
  if (!size || size > 512 * 1024 * 1024) throw new Error(`Invalid update package size for ${name}`)
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(path)) hash.update(chunk)
  assets[kind] = { name, size, sha256: hash.digest('hex') }
}
const manifest = JSON.stringify({ version, notes, assets })
await writeFile('dist/recho-update.json', manifest)
await writeFile('dist/recho-update.json.sig', sign(null, Buffer.from(manifest), key).toString('base64'))
