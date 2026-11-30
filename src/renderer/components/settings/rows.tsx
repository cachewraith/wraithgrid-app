// One setting per row: its name and at most one short line on the left, the control on the
// right. `prefSwitch`, `prefPick` and `prefStep` make rows for src/shared/prefs.ts options.
import { useId, type FC, type ReactNode } from 'react'
import { PREFS, type PrefKey, type Prefs } from '@shared/prefs'
import { useActions, useApp, usePref } from '../../app/services'
import { Select } from '../Select'

/** What a page holds: a row, and the words search finds it by. */
export interface Item {
  title: string
  /** More words for search. */
  words?: string
  Row: FC
}

export function Row({
  title,
  desc,
  off = false,
  stack = false,
  id,
  children
}: {
  title: string
  desc?: ReactNode
  /** Another setting makes this one do nothing: dimmed, and out of reach. */
  off?: boolean
  /** The control sits under the text (a wide one). */
  stack?: boolean
  id?: string
  children?: ReactNode
}) {
  return (
    <div className={`set-row${off ? ' off' : ''}${stack ? ' stack' : ''}`} inert={off}>
      <div className="set-tx">
        <div className="set-t" id={id}>
          {title}
        </div>
        {desc ? <div className="set-d">{desc}</div> : null}
      </div>
      {children ? <div className="set-c">{children}</div> : null}
    </div>
  )
}

export function Switch({
  on,
  labelledBy,
  onChange
}: {
  on: boolean
  labelledBy: string
  onChange: (on: boolean) => void
}) {
  return (
    <button
      type="button"
      className={`sw${on ? ' on' : ''}`}
      role="switch"
      aria-checked={on}
      aria-labelledby={labelledBy}
      onClick={() => onChange(!on)}
    />
  )
}

export function Stepper({
  label,
  text,
  min,
  max,
  onStep
}: {
  label: string
  text: string
  min: boolean
  max: boolean
  onStep: (by: -1 | 1) => void
}) {
  return (
    <div className="step" role="group" aria-label={label}>
      <button type="button" aria-label={`${label}: less`} disabled={min} onClick={() => onStep(-1)}>
        −
      </button>
      <span aria-live="polite">{text}</span>
      <button type="button" aria-label={`${label}: more`} disabled={max} onClick={() => onStep(1)}>
        +
      </button>
    </div>
  )
}

type BoolKey = { [K in PrefKey]: Prefs[K] extends boolean ? K : never }[PrefKey]
/** Whether the rest of the settings leave this one something to do. */
type When = (p: Prefs, notifyPanes: boolean) => boolean

function useWhen(when: When | undefined): boolean {
  return useApp((s) =>
    when ? !when(s.config.settings.prefs, s.config.settings.notifyPanes) : false
  )
}

export function prefSwitch(key: BoolKey, title: string, desc?: string, when?: When): Item {
  function PrefSwitch() {
    const id = useId()
    const actions = useActions()
    const on = usePref(key)
    const off = useWhen(when)
    return (
      <Row title={title} desc={desc} off={off} id={id}>
        <Switch on={on} labelledBy={id} onChange={(v) => actions.setPref(key, v)} />
      </Row>
    )
  }
  return { title, words: desc, Row: PrefSwitch }
}

/** A choice, its labels in the order of the option's values. */
export function prefPick<K extends PrefKey>(
  key: K,
  title: string,
  labels: readonly string[],
  desc?: string,
  when?: When
): Item {
  const spec = PREFS[key] as { of: readonly (string | number)[] }
  function PrefPick() {
    const actions = useActions()
    const value = usePref(key)
    const off = useWhen(when)
    return (
      <Row title={title} desc={desc} off={off}>
        <Select
          label={title}
          value={String(value)}
          options={spec.of.map((v, i) => ({ value: String(v), label: labels[i] ?? String(v) }))}
          onChange={(v) => actions.setPref(key, spec.of.find((x) => String(x) === v) as Prefs[K])}
        />
      </Row>
    )
  }
  return { title, words: `${desc ?? ''} ${labels.join(' ')}`, Row: PrefPick }
}

type IntKey = { [K in PrefKey]: (typeof PREFS)[K] extends { kind: 'int' } ? K : never }[PrefKey]

export function prefStep(
  key: IntKey,
  title: string,
  by: number,
  show: (n: number) => string,
  desc?: string
): Item {
  const spec = PREFS[key]
  function PrefStep() {
    const actions = useActions()
    const value = usePref(key)
    return (
      <Row title={title} desc={desc}>
        <Stepper
          label={title}
          text={show(value)}
          min={value <= spec.min}
          max={value >= spec.max}
          onStep={(d) =>
            actions.setPref(key, Math.min(spec.max, Math.max(spec.min, value + d * by)))
          }
        />
      </Row>
    )
  }
  return { title, words: desc, Row: PrefStep }
}

/** A row written by hand, with the words search finds it by. */
export const item = (title: string, Component: FC, words?: string): Item => ({
  title,
  words,
  Row: Component
})
