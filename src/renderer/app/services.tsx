import type { PrefKey, Prefs } from '@shared/prefs'
import { createContext, useContext, type ReactNode } from 'react'
import { useStore, type StoreApi } from 'zustand'
import type { WraithApi } from '@shared/ipc-contract'
import type { ChatBus } from '../lib/chat-bus'
import type { PtyBus } from '../lib/pty-bus'
import type { RectRegistry } from '../lib/scheduling'
import type { RelayHost } from '../lib/relay/host'
import type { SpeechPlayer } from '../lib/speech-player'
import type { AppState } from './store'

/** Built once in main.tsx (the composition root) and handed down through context. */
export interface Services {
  api: WraithApi
  bus: PtyBus
  chat: ChatBus
  rects: RectRegistry
  store: StoreApi<AppState>
  /** The relay to a paired web app (Tauri app only: needs `api.cloud`). */
  relay?: RelayHost
  /** Read aloud; none: no Read aloud button (tests). */
  speech?: SpeechPlayer
}

const ServicesContext = createContext<Services | null>(null)

export function ServicesProvider({
  services,
  children
}: {
  services: Services
  children: ReactNode
}) {
  return <ServicesContext.Provider value={services}>{children}</ServicesContext.Provider>
}

export function useServices(): Services {
  const s = useContext(ServicesContext)
  if (!s) throw new Error('ServicesProvider is missing')
  return s
}

/** Select from the app store. Return primitives or stable references (or wrap in useShallow). */
export function useApp<T>(selector: (s: AppState) => T): T {
  return useStore(useServices().store, selector)
}

/** Actions never change identity, so components can grab them without re-rendering. */
export function useActions(): AppState {
  return useServices().store.getState()
}

/** One option of the settings screen. */
export function usePref<K extends PrefKey>(key: K): Prefs[K] {
  return useApp((s) => s.config.settings.prefs[key])
}
