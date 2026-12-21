import { readFileSync } from 'node:fs'
import assert from 'node:assert/strict'

const { TAG, GITEE_TOKEN, GITHUB_SHA } = process.env
if (!GITEE_TOKEN) {
  console.warn('::warning::Set GITEE_TOKEN to enable the Gitee release mirror')
  process.exit(0)
}
assert.match(TAG, /^v\d+\.\d+\.\d+$/)
const api = 'https://gitee.com/api/v5/repos/inuyashajyy/recho'
async function request(path, method = 'GET', data) {
  const headers = { Authorization: 'token ' + GITEE_TOKEN }
  let body = data
  if (data && !(data instanceof FormData)) {
    headers['Content-Type'] = 'application/json'
    body = JSON.stringify(data)
  }
  const res = await fetch(api + path, { method, headers, body, redirect: 'error' })
  if (res.status === 404 && path.startsWith('/releases/tags/')) return null
  if (!res.ok) throw Error(`${method} ${path}: HTTP ${res.status}`)
  return res.json()
}

const { name, body, assets } = JSON.parse(readFileSync('release.json'))
const version = TAG.slice(1)
const files = ['macos-@.zip', 'macos-@.dmg', 'windows-@.zip', 'windows-@.exe']
  .map(file => 'recho-' + file.replace('@', version))
for (const file of files) assert(assets.some(asset => asset.name === file && asset.size > 0), file)

// Require the linked repository to contain the exact revision before creating a tag.
const commit = await request('/commits/' + GITHUB_SHA)
assert.equal(commit.sha, GITHUB_SHA)
const existing = await request('/releases/tags/' + TAG)
const metadata = { tag_name: TAG, name: name || TAG, body: body || TAG, prerelease: false }
const release = existing
  ? await request('/releases/' + existing.id, 'PATCH', metadata)
  : await request('/releases', 'POST', { ...metadata, target_commitish: GITHUB_SHA })
const path = '/releases/' + release.id + '/attach_files'
const uploaded = await request(path)
for (const file of files) {
  const data = readFileSync('dist/' + file)
  assert.equal(data.length, assets.find(asset => asset.name === file).size)
  const previous = uploaded.find(asset => asset.name === file)
  if (previous) {
    assert.equal(Number(previous.size), data.length, file + ' size mismatch')
    continue
  }
  const form = new FormData()
  form.set('file', new Blob([data]), file)
  await request(path, 'POST', form)
  console.log('Uploaded', file)
}
