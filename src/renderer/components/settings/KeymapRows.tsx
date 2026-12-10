// Settings → Keyboard: every command of the keymap in groups, with search. A row's keys are a
// button that records the next chord (Esc cancels, Backspace leaves it without a key), a
// `when` picker, and Reset when it differs from the default. Rules live in app/shortcuts.ts.
import { useEffect, useMemo, useRef, useState } from 'react'
import { SHORTCUT_IDS, SHORTCUT_WHENS, type ShortcutId, type ShortcutWhen } from '@shared/types'
import {
  IS_MAC,
  SHORTCUT_GROUP,
  SHORTCUT_GROUPS,
  SHORTCUT_LABEL,
  WHEN_LABEL,
  bindingFromEvent,
  bindingHint,
  bindingKeys,
  bindingProblem,
  buildKeymap,
  defaultEntry,
  fixedRows,
  setRecordingShortcut,
  settingFor,
  type KeyEntry
} from '../../app/shortcuts'
import { useActions, useApp } from '../../app/services'
import { matches } from '../../lib/search'
import { Select } from '../Select'

const WHEN_OPTIONS = SHORTCUT_WHENS.map((w) => ({ value: w, label: WHEN_LABEL[w] }))

/** `chord`: one binding, so a `/` is the key itself, not the "↑ / ↓" separator. */
function Keys({ keys, chord = false }: { keys: string[]; chord?: boolean }) {
  return (
    <>
      {keys.map((k, i) =>
        !chord && (k === '…' || k === '/') ? <span key={i}>{k}</span> : <kbd key={i}>{k}</kbd>
      )}
    </>
  )
}

export function KeymapList() {
  const { updateConfig } = useActions()
  const saved = useApp((s) => s.config.settings.shortcuts)
  const map = useMemo(() => buildKeymap(saved), [saved])
  const [query, setQuery] = useState('')
  const [recording, setRecording] = useState<ShortcutId | null>(null)
  const [error, setError] = useState<{ id: ShortcutId; text: string } | null>(null)
  const recBtn = useRef<HTMLButtonElement | null>(null)

  /** Saves `entry` for `id` when the rules allow it; else says why on its row. */
  const put = (id: ShortcutId, entry: KeyEntry): void => {
    const problem = entry.chord ? bindingProblem(entry.chord, id, entry.when, map, IS_MAC) : null
    setError(problem ? { id, text: problem } : null)
    if (problem) return
    updateConfig((c) => {
      const shortcuts = { ...c.settings.shortcuts }
      const value = settingFor(id, entry)
      if (value === undefined) delete shortcuts[id]
      else shortcuts[id] = value
      return { ...c, settings: { ...c.settings, shortcuts } }
    })
  }

  // While recording, the next chord is the key; it never reaches the app or a pane.
  useEffect(() => {
    if (!recording) return
    const id = recording
    setRecordingShortcut(true)
    const stop = (): void => setRecording(null)
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Tab') return stop()
      e.preventDefault()
      e.stopImmediatePropagation()
      if (e.key === 'Escape') return stop()
      const plain = !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey
      if (e.key === 'Backspace' && plain) {
        stop()
        return put(id, { chord: null, when: map[id].when })
      }
      const b = bindingFromEvent(e)
      if (!b) return
      stop()
      put(id, { chord: b, when: map[id].when })
    }
    const onDown = (e: PointerEvent): void => {
      if (!(e.target instanceof Node && recBtn.current?.contains(e.target))) stop()
    }
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('pointerdown', onDown, true)
      setRecordingShortcut(false)
    }
  })

  const reset = (id: ShortcutId): void => {
    const d = defaultEntry(id)
    // Its default keys may have gone to another command meanwhile.
    const problem = d.chord ? bindingProblem(d.chord, id, d.when, map, IS_MAC) : null
    if (problem) return setError({ id, text: `${problem} Change that one first.` })
    setError(null)
    updateConfig((c) => {
      const shortcuts = { ...c.settings.shortcuts }
      delete shortcuts[id]
      return { ...c, settings: { ...c.settings, shortcuts } }
    })
  }

  const resetAll = (): void => {
    setError(null)
    setRecording(null)
    updateConfig((c) => ({ ...c, settings: { ...c.settings, shortcuts: {} } }))
  }

  const q = query.trim()
  const fixed = fixedRows()
  const hit = (...texts: string[]): boolean => !q || matches(q, texts.join(' '))
  const changed = Object.keys(saved).length > 0

  const groups = SHORTCUT_GROUPS.map((group) => ({
    group,
    ids: SHORTCUT_IDS.filter(
      (id) =>
        SHORTCUT_GROUP[id] === group &&
        hit(SHORTCUT_LABEL[id], group, bindingHint(map[id].chord), WHEN_LABEL[map[id].when])
    ),
    fixed: fixed.filter((r) => r.group === group && hit(r.label, group, r.keys.join(' ')))
  })).filter((g) => g.ids.length || g.fixed.length)

  return (
    <div className="srow km">
      <input
        className="inpt km-find"
        type="search"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder="Search commands and keys"
        aria-label="Search shortcuts"
        spellCheck={false}
      />
      {groups.length ? null : <p className="hint">No command matches “{q}”.</p>}
      {groups.map((g) => (
        <section key={g.group} className="km-grp" aria-label={g.group}>
          <h3 className="km-h">{g.group}</h3>
          {g.ids.map((id) => {
            const entry = map[id]
            const label = SHORTCUT_LABEL[id]
            const rec = recording === id
            return (
              <div key={id} className="km-row">
                <span className="km-name">{label}</span>
                <button
                  ref={rec ? recBtn : undefined}
                  type="button"
                  className={`km-keys keys${rec ? ' rec' : ''}`}
                  aria-label={`Change shortcut: ${label} (${rec ? 'recording' : bindingHint(entry.chord)})`}
                  title="Click, then press the new keys. Esc cancels, Backspace leaves it without a key."
                  onClick={() => {
                    setError(null)
                    setRecording(rec ? null : id)
                  }}
                >
                  {rec ? (
                    <span className="hint" role="status">
                      Press the new keys…
                    </span>
                  ) : entry.chord ? (
                    <Keys keys={bindingKeys(entry.chord)} chord />
                  ) : (
                    <span className="km-none">None</span>
                  )}
                </button>
                <Select
                  label={`Where ${label} works`}
                  value={entry.when}
                  options={WHEN_OPTIONS}
                  onChange={(w) => put(id, { chord: entry.chord, when: w as ShortcutWhen })}
                />
                <span className="km-reset">
                  {saved[id] !== undefined ? (
                    <button
                      type="button"
                      className="btn gh sm"
                      aria-label={`Reset shortcut: ${label}`}
                      onClick={() => reset(id)}
                    >
                      Reset
                    </button>
                  ) : null}
                </span>
                {error?.id === id ? (
                  <span className="hint err km-err" role="alert">
                    {error.text}
                  </span>
                ) : null}
              </div>
            )
          })}
          {g.fixed.map((r) => (
            <div key={r.label} className="km-row fixed">
              <span className="km-name">{r.label}</span>
              <span className="km-keys keys">
                <Keys keys={r.keys} />
              </span>
              <span className="km-fixed hint">Fixed</span>
              <span className="km-reset" />
            </div>
          ))}
        </section>
      ))}
      <div className="km-ft">
        <span className="hint">
          {IS_MAC ? '⌘' : 'Ctrl'} with Shift or Alt works everywhere; a plain{' '}
          {IS_MAC ? '⌘' : 'Ctrl'} chord only away from terminals. Function keys work alone.
        </span>
        <button type="button" className="btn gh sm" disabled={!changed} onClick={resetAll}>
          Reset all
        </button>
      </div>
    </div>
  )
}
