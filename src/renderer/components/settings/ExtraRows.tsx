// Hand-made rows for options that need more than a switch or a pick: the Snooze menu's
// presets, Read aloud's voice (the window's own list), and each chat CLI's extra arguments.
import { useEffect, useId, useState } from 'react'
import { AGENT_CLI_LABEL } from '@shared/agent-clis'
import { ARGS_CLIS, CLI_ARGS_PREF, extraArgs } from '@shared/cli-args'
import { PREFS } from '@shared/prefs'
import { useActions, usePref } from '../../app/services'
import { parseSnoozePresets, SNOOZE_PRESETS_MAX } from '../../lib/snooze'
import { Select } from '../Select'
import { Row } from './rows'

export function SnoozePresetsRow() {
  const actions = useActions()
  const text = usePref('snoozePresets')
  const { ignored } = parseSnoozePresets(text)
  return (
    <Row
      title="Snooze menu"
      desc={
        ignored.length
          ? `Left out: ${ignored.join(', ')}`
          : `Comma-separated: 30m, 2h, 18:00, tomorrow 09:00, mon 09:00. Up to ${SNOOZE_PRESETS_MAX}.`
      }
    >
      <input
        className="inpt set-snooze"
        aria-label="Snooze menu"
        value={text}
        maxLength={PREFS.snoozePresets.max}
        spellCheck={false}
        onChange={(e) => actions.setPref('snoozePresets', e.target.value)}
      />
      {text !== PREFS.snoozePresets.def ? (
        <button
          className="btn"
          onClick={() => actions.setPref('snoozePresets', PREFS.snoozePresets.def)}
        >
          Reset
        </button>
      ) : null}
    </Row>
  )
}

/** The window's speech voices, as they load (Chromium lists none on the first call). */
function useVoices(): SpeechSynthesisVoice[] {
  const synth = typeof speechSynthesis === 'undefined' ? null : speechSynthesis
  const [voices, setVoices] = useState<SpeechSynthesisVoice[]>(() => synth?.getVoices() ?? [])
  useEffect(() => {
    if (!synth) return
    const read = (): void => setVoices(synth.getVoices())
    synth.addEventListener('voiceschanged', read)
    return () => synth.removeEventListener('voiceschanged', read)
  }, [synth])
  return voices
}

export function ReadVoiceRow() {
  const actions = useActions()
  const saved = usePref('readVoice')
  const voices = useVoices()
  const names = [...new Set(voices.map((v) => v.name))]
  const options = [
    { value: '', label: 'Default' },
    ...voices
      .filter((v, i) => names.indexOf(v.name) === i)
      .map((v) => ({ value: v.name, label: v.lang ? `${v.name} (${v.lang})` : v.name })),
    // Chosen on another computer, or not loaded yet.
    ...(saved && !names.includes(saved) ? [{ value: saved, label: `${saved} (not here)` }] : [])
  ]
  return (
    <Row
      title="Read aloud voice"
      desc={
        voices.length
          ? undefined
          : "This window has no voices of its own: the computer's speech command reads aloud."
      }
    >
      <Select
        label="Read aloud voice"
        value={saved}
        options={options}
        onChange={(v) => actions.setPref('readVoice', v)}
      />
    </Row>
  )
}

function CliArgsLine({ cli }: { cli: (typeof ARGS_CLIS)[number] }) {
  const id = useId()
  const actions = useActions()
  const key = CLI_ARGS_PREF[cli]
  const text = usePref(key) as string
  const r = extraArgs(cli, text)
  const note = r.error
    ? `${r.error} Nothing is added.`
    : r.dropped.length
      ? `Left out (Wraithgrid sets them): ${r.dropped.join(' ')}`
      : null
  return (
    <li>
      <label className="set-args-cli" htmlFor={id}>
        {AGENT_CLI_LABEL[cli]}
      </label>
      <span className="set-args-in">
        <input
          id={id}
          className="inpt mono"
          value={text}
          maxLength={1000}
          placeholder="none"
          spellCheck={false}
          onChange={(e) => actions.setPref(key, e.target.value.replace(/[\r\n]/g, ' '))}
        />
        {note ? <span className="set-d">{note}</span> : null}
      </span>
    </li>
  )
}

export function CliArgsRow() {
  return (
    <Row
      title="Extra arguments for chats"
      desc="Added after Wraithgrid's own when a chat starts, split like a shell line but never run through one."
      stack
    >
      <ul className="set-list set-args" aria-label="Extra arguments for chats">
        {ARGS_CLIS.map((cli) => (
          <CliArgsLine key={cli} cli={cli} />
        ))}
      </ul>
    </Row>
  )
}
