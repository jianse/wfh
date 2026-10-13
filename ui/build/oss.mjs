import OSS from 'ali-oss'
import CONFIG from './oss-config.mjs'

import fs from 'node:fs/promises'
import path from 'node:path'
import { createGzip } from 'node:zlib'
import { createReadStream } from 'node:fs'
import { pipeline } from 'node:stream/promises'
import { duplexPair } from 'node:stream'

const DIST_DIR = 'dist'

/**
 * Bucket prefix the site is served from.
 *
 * Keep it in sync with the backend's `[data] site_root`, so the data it uploads
 * to `<site_root>/data/...` lines up with the rest of the site. An empty value
 * means the site lives at the bucket root.
 */
const SITE_ROOT = String(CONFIG.siteRoot || '').replace(/^\/+|\/+$/g, '')

/** Object key of a file of the built UI. */
function siteKey(name) {
  return SITE_ROOT ? `${SITE_ROOT}/${name}` : name
}

const store = new OSS(CONFIG)

// const objs = await store.list()

async function walk(root, walkFn) {
  const items = await fs.readdir(root)

  for (const item of items) {
    let itemPath = path.posix.join(root, item)

    const stats = await fs.stat(itemPath)

    if (stats.isDirectory()) {
      await walk(itemPath, walkFn)
    } else {
      await walkFn(itemPath)
    }
  }
  // console.log(dir)
}

async function doGzip(path, dest) {
  const gzip = createGzip()
  const source = createReadStream(path)
  // const d
  await pipeline(source, gzip, dest)
}

/**
 *
 * @param {string} path
 */
async function onFile(path) {
  const ossKey = siteKey(path.replace('dist/', ''))
  if (path.startsWith('dist/data/') || path.startsWith('dist/locale/')) {
    // generated site files (export data set + language tables) are gzipped
    // console.log('visit path :', path)
    const [rx, tx] = duplexPair()
    doGzip(path, rx)
    const opts = {
      headers: {},
    }
    if (!path.endsWith('index.txt')) {
      opts.mime = 'application/json'
    } else {
      opts.mime = 'text/plain'
      opts.headers['Cache-Control'] = 'no-cache'
    }
    opts.headers['Content-Encoding'] = 'gzip'

    const r = await store.putStream(ossKey, tx, opts)
    console.log(r.name, r.res.statusMessage)
  } else {
    let opts = {
      headers: {},
    }
    if (ossKey === 'index.html') {
      opts.headers['Cache-Control'] = 'no-cache'
    }
    const r = await store.put(ossKey, path, opts)
    console.log(r.name, r.res.statusMessage)
  }
}

await walk(DIST_DIR, onFile)
