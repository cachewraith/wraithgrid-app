// Tauri's preview frame loader (#171), added to every frame of the app's window by
// preview.rs and window.rs (`initialization_script_for_all_frames`). It does nothing unless
// it runs in a page on this computer (localhost) framed directly by the app: the preview's
// <iframe>. There it keeps the page's console errors and failed requests for "Attach to
// chat", and runs the annotation picker the app sends (src/renderer/lib/annotate-page.ts)
// when Annotate is on. It only takes messages from the app's own origin.
;(function () {
  'use strict'
  var APP_ORIGINS = __WG_APP_ORIGINS__
  if (window.top === window || window.parent !== window.top) return
  var loc = window.location
  var host = loc.hostname
  if (loc.protocol !== 'http:' && loc.protocol !== 'https:') return
  if (host === 'tauri.localhost') return
  var local =
    host === 'localhost' ||
    host === '127.0.0.1' ||
    host === '[::1]' ||
    host === '::1' ||
    /\.localhost$/.test(host)
  if (!local) return

  var MAX = 20
  var errors = []
  var failed = []
  var push = function (list, v) {
    list.push(v)
    if (list.length > MAX) list.shift()
  }
  var text = function (v) {
    try {
      if (v instanceof Error) return v.message || String(v)
      if (typeof v === 'string') return v
      return JSON.stringify(v)
    } catch {
      return String(v)
    }
  }
  var abs = function (u) {
    try {
      return new URL(u, loc.href).href
    } catch {
      return String(u)
    }
  }

  // Console errors: console.error, uncaught errors and rejections.
  var consoleError = console.error
  console.error = function () {
    try {
      push(errors, Array.prototype.map.call(arguments, text).join(' ').slice(0, 600))
    } catch {
      // Never break the page's own logging.
    }
    return consoleError.apply(this, arguments)
  }
  window.addEventListener(
    'error',
    function (e) {
      var t = e.target
      // A resource that didn't load (img, script, link): a failed request.
      if (t && t !== window && t.nodeType === 1) {
        var url = t.currentSrc || t.src || t.href
        if (!url) return
        var entry = performance.getEntriesByName && performance.getEntriesByName(abs(url))[0]
        var status = entry && entry.responseStatus
        push(failed, {
          method: 'GET',
          url: abs(url),
          result: status ? String(status) : 'failed to load'
        })
        return
      }
      var where = e.filename ? ' (' + e.filename.split('/').pop() + ':' + (e.lineno || 0) + ')' : ''
      push(errors, (e.message || 'Error') + where)
    },
    true
  )
  window.addEventListener('unhandledrejection', function (e) {
    push(errors, 'Unhandled rejection: ' + text(e.reason).slice(0, 560))
  })
  // Failed fetches (status 400 or more, or no answer); the page gets the same result.
  var pageFetch = window.fetch
  if (typeof pageFetch === 'function') {
    window.fetch = function (input, init) {
      var method = (init && init.method) || (input && input.method) || 'GET'
      var url = abs(typeof input === 'string' ? input : (input && input.url) || String(input))
      return pageFetch.apply(this, arguments).then(
        function (r) {
          if (r.status >= 400)
            push(failed, {
              method: String(method).toUpperCase(),
              url: url,
              result: String(r.status)
            })
          return r
        },
        function (err) {
          push(failed, { method: String(method).toUpperCase(), url: url, result: 'network error' })
          throw err
        }
      )
    }
  }

  var origin = null
  var picker = null
  var post = function (m) {
    if (origin) window.parent.postMessage({ wgAnnotate: m }, origin)
  }
  window.addEventListener(
    'message',
    function (e) {
      if (e.source !== window.parent || APP_ORIGINS.indexOf(e.origin) < 0) return
      var cmd = e.data && e.data.wgAnnotate
      if (!cmd || typeof cmd !== 'object') return
      origin = e.origin
      if (cmd.type === 'report')
        return post({ type: 'report', errors: errors.slice(), failed: failed.slice() })
      if (cmd.type === 'load') {
        if (!picker && typeof cmd.code === 'string') {
          try {
            picker = new Function('post', cmd.code)(post)
          } catch {
            // The page's Content-Security-Policy forbids it: Annotate says it can't start.
          }
        }
        return
      }
      if (picker) picker(cmd)
    },
    true
  )
  var hello = function () {
    for (var i = 0; i < APP_ORIGINS.length; i++) {
      try {
        window.parent.postMessage({ wgAnnotate: { type: 'hello' } }, APP_ORIGINS[i])
      } catch {
        // Not a valid origin on this platform.
      }
    }
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', hello)
  else hello()
})()
