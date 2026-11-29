// A stand-in dev server for the web preview e2e (#74): prints its address like Vite does.
import http from 'node:http'
import process from 'node:process'

const page = (title) =>
  `<!doctype html><title>${title}</title><h1>${title}</h1><a id="two" href="/two">two</a>`
// The first page logs an error and asks for an image that isn't there (Attach to chat's report).
const broken = '<script>console.error("BOOM in app")</script><img src="/missing.png">'
// Annotate (#171): a page with things to point at, and a link that must not navigate meanwhile.
const annotate = `<!doctype html><title>ANNOTATE</title>
<style>body{font:16px system-ui;margin:24px}.card{border:1px solid #ccc;border-radius:8px;padding:16px;margin:0 0 16px;width:360px}
.btn{font:600 14px/20px system-ui;padding:6px 12px;margin:0;color:#fff;background:#2563eb;border:0;border-radius:6px}</style>
<h1>ANNOTATE</h1><p><a id="away" href="/two">Go to page two</a></p>
<section class="card"><h2 class="title">Plans</h2><button class="btn primary" onclick="document.title='clicked'">Buy now</button></section>
<section class="card"><h2 class="title">Help</h2><p>Ask us anything.</p></section>`
const server = http.createServer((req, res) => {
  if (req.url === '/missing.png') {
    res.writeHead(404)
    return res.end()
  }
  res.writeHead(200, { 'content-type': 'text/html' })
  if (req.url === '/annotate') return res.end(annotate)
  res.end(req.url === '/two' ? page('PAGE TWO') : page('PREVIEW OK') + broken)
})
server.listen(0, '127.0.0.1', () => {
  process.stdout.write('\x1b[32m  VITE v0.0.0\x1b[39m  ready\n')
  process.stdout.write(`  ➜  Local:   http://127.0.0.1:${server.address().port}/\n`)
})
