import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

test('publish and retry without duplicating Gitee attachments', async t => {
  const cwd = process.cwd()
  const folder = mkdtempSync(join(tmpdir(), 'recho-release-'))
  process.chdir(folder)
  t.after(() => {
    process.chdir(cwd)
    rmSync(folder, { recursive: true })
  })
  Object.assign(process.env, { TAG: 'v1.2.3', GITHUB_SHA: 'abc', GITEE_TOKEN: 'test' })
  mkdirSync('dist')
  const files = ['macos.zip', 'macos.dmg', 'windows.zip', 'windows.exe'].map(file =>
    'recho-' + file.replace('.', '-1.2.3.'))
  files.push('recho-update.json.sig', 'recho-update.json')
  const assets = files.map(name => {
    writeFileSync('dist/' + name, 'abc')
    return { name, size: 3 }
  })
  writeFileSync('release.json', JSON.stringify({ assets }))
  const uploaded = []
  const contents = new Map()
  const verified = []
  let release
  t.mock.method(globalThis, 'fetch', async (url, { method, body, headers }) => {
    if (url.includes('/releases/download/')) {
      assert.equal(headers, undefined)
      const file = url.split('/').at(-1)
      verified.push(file)
      return new Response(contents.get(file))
    }
    if (url.endsWith('/commits/abc')) return Response.json({ sha: 'abc' })
    if (url.endsWith('/tags/v1.2.3')) return release ? Response.json(release) : new Response(null, { status: 404 })
    if (url.endsWith('/attach_files')) {
      if (method === 'POST') {
        const file = body.get('file')
        const { name, size } = file
        assert.deepEqual(verified, files.slice(0, uploaded.length))
        uploaded.push({ name, size })
        contents.set(name, await file.arrayBuffer())
      }
      return Response.json(uploaded)
    }
    assert.equal(method, release ? 'PATCH' : 'POST')
    const metadata = JSON.parse(body)
    assert.equal(metadata.prerelease, method === 'POST')
    if (method === 'PATCH') assert.deepEqual(verified, files)
    release = { id: 42, ...metadata }
    return Response.json(release)
  })
  await import('./gitee-release.mjs')
  verified.length = 0
  await import('./gitee-release.mjs?retry')
  assert.deepEqual(uploaded, assets)
  assert.deepEqual(verified, files)

  // Equal sizes do not establish that the mirrored bytes are the same.
  verified.length = 0
  contents.set(files[0], 'bad')
  await assert.rejects(import('./gitee-release.mjs?corrupt'), /content mismatch/)
  assert.deepEqual(uploaded, assets)
  assert.deepEqual(verified, files.slice(0, 1))
})
