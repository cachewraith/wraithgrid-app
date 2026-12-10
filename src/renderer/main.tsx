import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import '@fontsource/geist/400.css'
import '@fontsource/geist/500.css'
import '@fontsource/geist/600.css'
import '@fontsource/geist/700.css'
import '@fontsource/jetbrains-mono/400.css'
import '@fontsource/jetbrains-mono/700.css'
import './styles/tokens.css'
import './styles/base.css'
import './styles/chat.css'
import './styles/sidebar.css'
import './styles/polish.css'
import './styles/ui.css'
import './styles/auth.css'
import './styles/refresh.css'
import './styles/first.css'
import './styles/parts.css'
import './styles/changes.css'
import './styles/lane.css'
import './styles/side-styles.css'
import './styles/running.css'
import { App } from './app/App'
import { ServicesProvider, type Services } from './app/services'
import { createAppStore } from './app/store'
import { ChatBus } from './lib/chat-bus'
import { makeThumbs } from './lib/chat-images'
import { PtyBus } from './lib/pty-bus'
import { RectRegistry } from './lib/scheduling'
import { RelayHost } from './lib/relay/host'
import { SpeechPlayer } from './lib/speech-player'

// Composition root: the only place services are constructed.
const api = window.wraith
const bus = new PtyBus(api.pty)
const rects = new RectRegistry()
const chat = new ChatBus(api.chat, undefined, makeThumbs)
const store = createAppStore({ api, bus, chat, rects })
// Quit and reload must not lose the last answer: views are saved on a debounce (#136).
api.chat.onFlush(() => {
  chat.flush()
  api.chat.flushed()
})
window.addEventListener('pagehide', () => chat.flush())
// The web app relay needs the Wraithgrid account (Tauri only).
const relay = api.cloud ? new RelayHost({ api: api.cloud, store, chat }) : undefined
// Read aloud: the window's own voices when it has any, else the OS speech command in main.
const synth = typeof speechSynthesis === 'undefined' ? null : speechSynthesis
synth?.getVoices() // starts loading them; Chromium lists none on the first call
const speech = new SpeechPlayer(() => ({
  synth,
  utterance:
    typeof SpeechSynthesisUtterance === 'undefined'
      ? null
      : (text) => new SpeechSynthesisUtterance(text),
  speak: (text) => api.speech.speak(text),
  stopSpeaking: () => api.speech.stop(),
  rate: store.getState().config.settings.prefs.readSpeed,
  voice: store.getState().config.settings.prefs.readVoice
}))
const services: Services = { api, bus, chat, rects, store, relay, speech }

// xterm measures glyphs when it opens, so the bundled fonts must be ready first.
const fontsReady = Promise.all(
  ['13px "JetBrains Mono"', 'bold 13px "JetBrains Mono"', '13px "Geist"'].map((f) =>
    document.fonts.load(f)
  )
).catch(() => undefined)

if (relay) {
  // Back online, or awake after sleep (a timer that fired far too late): reconnect web access now.
  window.addEventListener('online', () => relay.wake())
  let tick = Date.now()
  setInterval(() => {
    const now = Date.now()
    // Hidden windows' timers may be throttled to about a minute; a longer gap means sleep.
    if (now - tick > 150_000) relay.wake()
    tick = now
  }, 20_000)
}

void Promise.all([fontsReady, store.getState().init()]).then(() => {
  void relay?.start()
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <ServicesProvider services={services}>
        <App />
      </ServicesProvider>
    </StrictMode>
  )
})
