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
  const assets = ['macos.zip', 'macos.dmg', 'windows.zip', 'windows.exe'].map(file => {
    const name = 'recho-' + file.replace('.', '-1.2.3.')
    writeFileSync('dist/' + name, 'abc')
    return { name, size: 3 }
  })
  writeFileSync('release.json', JSON.stringify({ assets }))
  const uploaded = []
  let release
  t.mock.method(globalThis, 'fetch', async (url, { method, body }) => {
    if (url.endsWith('/commits/abc')) return Response.json({ sha: 'abc' })
    if (url.endsWith('/tags/v1.2.3')) return release ? Response.json(release) : new Response(null, { status: 404 })
    if (url.endsWith('/attach_files')) {
      if (method === 'POST') {
        const { name, size } = body.get('file')
        uploaded.push({ name, size })
      }
      return Response.json(uploaded)
    }
    assert.equal(method, release ? 'PATCH' : 'POST')
    release = { id: 42, ...JSON.parse(body) }
    return Response.json(release)
  })
  await import('./gitee-release.mjs')
  await import('./gitee-release.mjs?retry')
  assert.deepEqual(uploaded, assets)
})
