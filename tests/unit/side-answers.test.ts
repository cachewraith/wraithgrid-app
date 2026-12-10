import { describe, expect, it } from 'vitest'
import type { ChatItem } from '../../src/renderer/lib/chat-thread'
import { sideAnswers } from '../../src/renderer/lib/side-answers'

// A side chat answer in several text parts gets Copy / Add to chat once, for the whole answer.
const user = (id: string): ChatItem => ({ kind: 'user', id, text: 'q', images: 0 })
const said = (id: string, text: string): ChatItem => ({ kind: 'assistant', id, text })
const tool = (id: string): ChatItem =>
  ({
    kind: 'tool',
    id,
    name: 'Read',
    toolKind: 'read',
    subtitle: 'a.ts',
    preview: null,
    output: 'ok',
    isError: false,
    approval: null
  }) as ChatItem
const turn = (id: string): ChatItem =>
  ({ kind: 'turn', id, costUsd: null, durationMs: 1, error: null }) as ChatItem

describe('sideAnswers', () => {
  it('one entry per answer, on its last part, with every part joined', () => {
    const items = [
      user('u1'),
      said('a1', 'Looking.'),
      tool('t1'),
      said('a2', 'Found it.'),
      turn('e1')
    ]
    expect([...sideAnswers(items, false)]).toEqual([['a2', 'Looking.\n\nFound it.']])
  })

  it('each answer separately', () => {
    const items = [user('u1'), said('a1', 'one'), turn('e1'), user('u2'), said('a2', 'two')]
    expect([...sideAnswers(items, false)]).toEqual([
      ['a1', 'one'],
      ['a2', 'two']
    ])
  })

  it('the answer still streaming gets none yet', () => {
    const items = [user('u1'), said('a1', 'one'), turn('e1'), user('u2'), said('a2', 'tw')]
    expect([...sideAnswers(items, true)]).toEqual([['a1', 'one']])
  })

  it('no entry for an answer with no text', () => {
    expect(sideAnswers([user('u1'), tool('t1'), turn('e1')], false).size).toBe(0)
    expect(sideAnswers([user('u1'), said('a1', '  '), turn('e1')], false).size).toBe(0)
  })
})
