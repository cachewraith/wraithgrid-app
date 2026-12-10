import { useActions, usePref } from '../../app/services'
import { IS_MAC, SHORTCUT_HINT, isCommandKey } from '../../app/shortcuts'
import {
  EMPTY_HISTORY,
  editKind,
  endsWord,
  isRedoKey,
  isUndoKey,
  record,
  redo,
  undo,
  type EditKind,
  type TextHistory,
  type TextSnap
} from '@shared/text-undo'
import {
  useEffect,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type ReactNode,
  type RefObject
} from 'react'
import {
  CHAT_FILES_MAX,
  CHAT_IMAGE_MAX,
  CHAT_IMAGE_TYPES,
  CHAT_IMAGES_MAX,
  withAttachments,
  type ChatDrop,
  type ChatImage,
  type ChatImageType,
  type ChatPickResult
} from '@shared/chat'
import { baseName } from '@shared/paths'
import {
  IconArrowUp,
  IconClock,
  IconClose,
  IconFile,
  IconGlobe,
  IconMic,
  IconPaperclip,
  IconQuote,
  IconRace,
  IconStop
} from '../icons'
import { ContextMenu, type MenuPoint } from '../ContextMenu'
import { toLocal } from '@shared/schedule'
import {
  fileItem,
  fileQuery,
  mentionQuery,
  rankSlash,
  slashMenuItems,
  slashQuery,
  type SlashItem
} from '../../lib/slash'
import { enterSends } from '../../lib/send-key'
import { SlashMenu, slashOptionId } from './SlashMenu'
import { ImageViewer } from './ImageViewer'
import { QUOTES_MAX, makeQuote, withQuotes, type Quote } from '../../lib/quotes'
import { NOT_BROWSING, atEdge, historyStep, type HistoryNav } from '../../lib/prompt-history'
import { insertSpoken, megabytes, percent } from '../../lib/voice'
import type { VoiceApi } from '@shared/ipc-contract'
import { addToDraft } from '../../lib/first-screen'
import { useTypewriter, useVoiceTyping } from './useVoiceTyping'
import { VoiceRecorder } from './VoiceRecorder'
import { draftSaver, loadDraft, localStore } from '../../lib/drafts'
import { dropStash, pushStash, readStash, takeStash, type Stashed } from '../../lib/stash'
import { StashMenu } from './StashMenu'

interface Props {
  placeholder: string
  /** The process is up; before that (and after it ended) nothing can be sent. */
  ready: boolean
  busy: boolean
  /** A message sent while it works joins the running turn, rather than waiting for its end. */
  steer?: boolean
  /** Prompts sent in this chat, oldest first: ↑/↓ step through them (#132). */
  history?: readonly string[]
  /** Claude's questions are open above (#127): the box dims; it still works. */
  waiting?: boolean
  /** Take keyboard focus (the pane was focused). */
  autoFocus: boolean
  /** Shown under the box: the folder, and so on. */
  meta: string[]
  /** The model picker, first in the row under the box. */
  model?: ReactNode
  /** The `/` menu's items; empty: no menu. */
  commands?: SlashItem[]
  /** The `@` menu's paths under the chat's folder for what was typed (#159); no prop, no menu. */
  onListFiles?: (query: string) => Promise<string[]>
  /** A Wraithgrid or terminal-only command was picked (the box is cleared). */
  onCommand?: (item: SlashItem) => void
  /** Shift+Tab: the next permission mode, as in Claude Code. */
  onCycleMode?: () => void
  onSend: (text: string, images: ChatImage[]) => void
  onStop: () => void
  /** The attach button: main's file picker; no prop, no button. */
  onPickFiles?: () => Promise<ChatPickResult | null>
  /** A dropped file's path on disk ('' when it has none). */
  filePath?: (file: File) => string
  /** "Send later" (#77): the clock button; `reset` names the account's reset, null if unknown. */
  /** Something handed to this chat (a preview report, #74): added to the draft, not sent. */
  drop?: ChatDrop | null
  onDropTaken?: () => void
  /** Text selected in the chat to reply to (#164): added as a quote once per id, not sent. */
  quote?: { id: number; text: string } | null
  sendLater?: {
    reset: { label: string; hint: string } | null
    onQueue: (text: string, when: number | 'reset') => void
  }
  /** Voice typing (Tauri): the mic button; what's said goes into the box, never sent. */
  voice?: VoiceApi
  handle?: RefObject<ComposerHandle | null>
  /** Text came or went (the first screen steps back while there is some). */
  onDraft?: (has: boolean) => void
  /** ↓ in the empty box: to the rows under it; false when there are none. */
  onDown?: () => boolean
  /** "Race this prompt…" (#168): the box's text to several agents at once; no prop, no button. */
  onRace?: (text: string) => void
  /** The chat's pane id: its unsent text and quotes are kept under it (`wg.draft.<id>`). */
  draftKey?: string
}

/** What the first screen's rows do to the box (#176): add to it, queue it, focus it. */
export interface ComposerHandle {
  add: (text: string) => void
  queue: (when: number | 'reset') => void
  focus: () => void
  /** What Send would send now (text, reports and quotes), left in the box. */
  text: () => string
}

const hm = (ms: number): string => toLocal(ms).slice(11)

/** Reads a pasted image as base64, or null when it is too big or not a kind agents take. */
function readImage(file: File): Promise<ChatImage | null> {
  if (!(CHAT_IMAGE_TYPES as readonly string[]).includes(file.type)) return Promise.resolve(null)
  return new Promise((resolve) => {
    const r = new FileReader()
    r.onload = () => {
      const data = String(r.result).replace(/^data:[^,]*,/, '')
      resolve(
        data.length <= CHAT_IMAGE_MAX ? { mediaType: file.type as ChatImageType, data } : null
      )
    }
    r.onerror = () => resolve(null)
    r.readAsDataURL(file)
  })
}

export function Composer({
  placeholder,
  ready,
  busy,
  steer = false,
  waiting = false,
  history = [],
  autoFocus,
  meta,
  model,
  commands = [],
  onListFiles,
  onCommand,
  onCycleMode,
  onSend,
  onStop,
  onPickFiles,
  filePath,
  sendLater,
  drop,
  onDropTaken,
  quote,
  voice: voiceApi,
  handle,
  onDraft,
  onDown,
  onRace,
  draftKey
}: Props) {
  const [laterMenu, setLaterMenu] = useState<MenuPoint | null>(null)
  /** "At a time…": the date field in place of the menu. */
  const [laterAt, setLaterAt] = useState<string | null>(null)
  const sendWith = usePref('sendWith')
  const slashSkills = usePref('slashSkills')
  /** Enter or Ctrl+Enter (⌘Enter) sends, as set; the other one starts a new line. */
  const sends = (e: { shiftKey: boolean; ctrlKey: boolean; metaKey: boolean }): boolean =>
    enterSends(sendWith, e, text)
  // What was left unsent in this chat last time (switching chats, a restart).
  const [saved] = useState(() => (draftKey ? loadDraft(localStore(), draftKey) : null))
  const [text, setText] = useState(saved?.text ?? '')
  const [images, setImages] = useState<ChatImage[]>([])
  /** The pasted image open full size before sending (#163). */
  const [preview, setPreview] = useState<number | null>(null)
  /** Attached files sent as paths, listed after the message. */
  const [files, setFiles] = useState<string[]>([])
  /** Reports handed in (a preview's), sent as text after the message. */
  const [notes, setNotes] = useState<{ label: string; text: string }[]>([])
  /** Parts of the chat this message replies to (#164), sent first as blockquotes. */
  const [quotes, setQuotes] = useState<Quote[]>(saved?.quotes ?? [])
  /** The quote card shown whole. */
  const [quoteOpen, setQuoteOpen] = useState<number | null>(null)
  const ref = useRef<HTMLTextAreaElement>(null)
  const listId = useId().replace(/:/g, '')
  // The draft is written a moment after each change, and at once when the box goes.
  const saver = useMemo(() => (draftKey ? draftSaver(localStore(), draftKey) : null), [draftKey])
  const typed = useRef(false)
  useEffect(() => {
    // Not on mount: the draft just read needs no write.
    if (typed.current) saver?.update({ text, quotes })
    typed.current = true
  }, [saver, text, quotes])
  useEffect(() => () => saver?.flush(), [saver])
  // The prompt stash (Ctrl+S): its list while open, above the box.
  const [stash, setStash] = useState<{
    at: { x: number; y: number }
    width: number
    items: Stashed[]
  } | null>(null)

  // The `/` menu: open while the first word starts with `/` and the caret is in it; a
  // `$word` anywhere opens it with the skills named that way (codex, #96), an `@word` with the
  // project's files, listed by main (#159).
  const [caret, setCaret] = useState(0)
  const [dismissed, setDismissed] = useState<string | null>(null)
  const slash = commands.length ? slashQuery(text, caret) : null
  const mentions = commands.filter((c) => c.sigil === '$')
  const mention = slash === null && mentions.length ? mentionQuery(text, caret) : null
  const at = slash === null && !mention && onListFiles ? fileQuery(text, caret) : null
  const query = slash ?? mention?.query ?? at?.query ?? null
  /** The last file list main answered; shown until the next one comes. */
  const [found, setFound] = useState<SlashItem[] | null>(null)
  if (!at && found) setFound(null)
  const asked = useRef(0)
  const fileAsk = at && dismissed !== text ? at.query : null
  useEffect(() => {
    if (fileAsk === null || !onListFiles) return
    const n = ++asked.current
    void onListFiles(fileAsk).then((paths) => {
      if (n === asked.current) setFound(paths.map(fileItem))
    })
  }, [fileAsk, onListFiles])
  const ranked =
    query === null || dismissed === text
      ? null
      : at
        ? found
        : rankSlash(mention ? mentions : slashMenuItems(commands, slashSkills), query)
  // A `$` that names no skill (a price, a shell variable), or an `@` no file matches, shows nothing.
  const open = ranked !== null && (!(mention || at) || ranked.length > 0)
  const items = ranked ?? []
  const menus = commands.length > 0 || !!onListFiles
  const [active, setActive] = useState(0)
  const [lastQuery, setLastQuery] = useState(query)
  if (query !== lastQuery) {
    setLastQuery(query)
    setActive(0)
  }
  // Undo / redo (#187): the box's own history, since the app writes its value. `sel` is the
  // selection as last seen, which a step goes back to.
  const undoHistory = useRef<TextHistory>(EMPTY_HISTORY)
  const sel = useRef({ start: 0, end: 0 })
  const syncCaret = (): void => {
    const box = ref.current
    setCaret(box?.selectionStart ?? 0)
    if (box) sel.current = { start: box.selectionStart, end: box.selectionEnd }
  }
  // Where the caret goes once a recalled or picked text is in the box: right after React put
  // it there, in the same task as the key. A frame later could land between someone's select
  // all and their typing, and collapse the selection so the text is added, not replaced.
  const placeCaret = useRef<{ text: string; at: number; end?: number; focus?: boolean } | null>(
    null
  )
  useLayoutEffect(() => {
    const p = placeCaret.current
    const box = ref.current
    placeCaret.current = null
    if (!p || !box || box.value !== p.text) return
    if (p.focus) box.focus()
    box.setSelectionRange(p.at, p.end ?? p.at)
    sel.current = { start: p.at, end: p.end ?? p.at }
  })
  // Voice typing (#185): the input row becomes a waveform, ✕ and ✓; what was said goes where the
  // caret was, once, on ✓, for the user to edit and send.
  const voice = useVoiceTyping(voiceApi)
  const vs = voice?.state.kind ?? 'idle'
  const listening = vs === 'recording'
  const recUi = listening || vs === 'transcribing'
  const heard = voice?.heard ?? null
  const openSettings = useActions().openSettings
  // What's been heard, typed out as you talk rather than appearing in jumps; shown faintly.
  const live = useTypewriter(voice?.live ?? '')
  // The box as it was when recording started: the words go in at its caret on ✓; ✕ puts the
  // caret back.
  const voiceAt = useRef<{ text: string; start: number; end: number } | null>(null)
  // ↑/↓ through sent prompts (#132); typing or sending ends browsing.
  const nav = useRef<HistoryNav>(NOT_BROWSING)
  const setHistory = (h: TextHistory): void => {
    undoHistory.current = h
    // Read by the app's shortcut handler: Ctrl+Shift+Z redoes here only with something to redo.
    ref.current?.toggleAttribute('data-redo', h.future.length > 0)
  }
  /** The box's text is about to become `next`: one undo step, or part of the typing before. */
  const note = (next: string, kind: EditKind = 'step', boundary = false): void =>
    setHistory(
      record(undoHistory.current, { text, ...sel.current }, next, kind, Date.now(), boundary)
    )
  const restore = (r: { history: TextHistory; snap: TextSnap } | null): void => {
    if (!r) return
    setHistory(r.history)
    nav.current = NOT_BROWSING
    setText(r.snap.text)
    setCaret(r.snap.start)
    // A `/` or `@` brought back opens no menu over it.
    setDismissed(r.snap.text)
    sel.current = { start: r.snap.start, end: r.snap.end }
    placeCaret.current = { text: r.snap.text, at: r.snap.start, end: r.snap.end }
  }
  const undoRedo = (again: boolean): void => {
    const box = ref.current
    const now: TextSnap = {
      text,
      start: box?.selectionStart ?? sel.current.start,
      end: box?.selectionEnd ?? sel.current.end
    }
    restore(again ? redo(undoHistory.current, now) : undo(undoHistory.current, now))
  }
  // The Edit menu's Undo/Redo (macOS) or the engine's own: the same history, not the browser's,
  // which lost track when the app wrote the value.
  const undoRedoNow = useRef<(again: boolean) => void>(() => {})
  useLayoutEffect(() => {
    undoRedoNow.current = undoRedo
  })
  useEffect(() => {
    const box = ref.current
    if (!box) return
    const before = (e: InputEvent): void => {
      if (e.inputType !== 'historyUndo' && e.inputType !== 'historyRedo') return
      e.preventDefault()
      if (!box.readOnly) undoRedoNow.current(e.inputType === 'historyRedo')
    }
    box.addEventListener('beforeinput', before)
    return () => box.removeEventListener('beforeinput', before)
  }, [])
  const recall = (dir: -1 | 1, box: HTMLTextAreaElement): boolean => {
    if (!atEdge(text, box.selectionStart, box.selectionEnd, dir)) return false
    const step = historyStep(history, nav.current, dir, text)
    if (!step) return false
    nav.current = step.nav
    note(step.text)
    setText(step.text)
    setCaret(step.text.length)
    // A recalled `/command` doesn't open the menu: ↑/↓ keep going through history.
    setDismissed(step.text)
    placeCaret.current = { text: step.text, at: step.text.length }
    return true
  }

  const putSpoken = (r: { text: string; caret: number }, focus: boolean): void => {
    nav.current = NOT_BROWSING
    placeCaret.current = { text: r.text, at: r.caret, focus }
    note(r.text)
    setText(r.text)
    setCaret(r.caret)
    setDismissed(r.text)
  }
  // Recording: remember the caret, keep the keyboard in the box (Esc, Enter, the shortcut) and lay
  // the recorder exactly over the input row, so nothing moves.
  useLayoutEffect(() => {
    const box = ref.current
    if (!recUi || !box) return
    voiceAt.current ??= { text: box.value, start: box.selectionStart, end: box.selectionEnd }
    box.parentElement?.style.setProperty('--rec-top', `${box.offsetTop}px`)
    if (listening) box.focus({ preventScroll: true })
  }, [recUi, listening])
  // Stopped: the final text replaces the live words.
  useEffect(() => {
    const box = ref.current
    if (!heard || !box) return
    const at = voiceAt.current
    voiceAt.current = null
    putSpoken(
      at
        ? insertSpoken(box.value, at.start, at.end, heard.text)
        : insertSpoken(box.value, box.selectionStart, box.selectionEnd, heard.text),
      true
    )
    // Once per result: putSpoken reads the draft as it is now.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [heard])
  // Cancelled, or nothing was said: the box is as it was, caret and all. (Text never changed.)
  useEffect(() => {
    const at = voiceAt.current
    const box = ref.current
    if (!at || !box || vs === 'recording' || vs === 'transcribing') return
    voiceAt.current = null
    if (vs === 'idle')
      putSpoken({ text: box.value, caret: Math.min(at.end, box.value.length) }, true)
    // Once per result: putSpoken reads the draft as it is now.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [vs])

  const pick = (item: SlashItem): void => {
    if (item.group === 'app' && !item.argumentHint) {
      note('')
      setText('')
      saver?.clear()
      onCommand?.(item)
      return
    }
    if (item.sigil === '@' && at) {
      // A file replaces the `@word`; a folder stays open (`@src/`) to go on into it.
      const dir = item.name.endsWith('/')
      const head = `${text.slice(0, at.start)}@${item.name}${dir ? '' : ' '}`
      const next = head + (dir ? text.slice(caret) : text.slice(caret).trimStart())
      note(next)
      setText(next)
      setCaret(head.length)
      placeCaret.current = { text: next, at: head.length, focus: true }
      return
    }
    // A `$` skill replaces the word being typed and keeps the rest; a `/` command is the text.
    const from = mention?.start ?? 0
    const head = item.sigil === '$' ? `${text.slice(0, from)}$${item.name} ` : `/${item.name} `
    const next = item.sigil === '$' ? head + text.slice(caret).trimStart() : head
    note(next)
    setText(next)
    setCaret(head.length)
    placeCaret.current = { text: next, at: head.length, focus: true }
  }

  useEffect(() => {
    if (autoFocus) ref.current?.focus({ preventScroll: true })
  }, [autoFocus])

  // Each drop once, by its id: into the draft while rendering, then the store lets it go.
  const [dropId, setDropId] = useState<number | null>(null)
  if (drop && drop.id !== dropId) {
    setDropId(drop.id)
    setImages([...images, ...drop.images].slice(0, CHAT_IMAGES_MAX))
    if (drop.text) setNotes([...notes, { label: drop.label, text: drop.text }])
    if (drop.prompt) setText(text.trim() ? `${drop.prompt}\n\n${text}` : drop.prompt)
  }
  useEffect(() => {
    if (dropId === null) return
    onDropTaken?.()
    ref.current?.focus()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dropId])
  // The same for a quote: kept while rendering, then the box takes focus with the draft as it was.
  const [quoteId, setQuoteId] = useState<number | null>(null)
  if (quote && quote.id !== quoteId) {
    setQuoteId(quote.id)
    const q = makeQuote(quote.text)
    if (q && quotes.length < QUOTES_MAX) setQuotes([...quotes, q])
  }
  useEffect(() => {
    if (quoteId !== null) ref.current?.focus()
  }, [quoteId])
  const withNotes = (body: string): string =>
    withQuotes(quotes, [body, ...notes.map((n) => n.text)].filter(Boolean).join('\n\n'))
  const canSend =
    ready &&
    (text.trim().length > 0 ||
      images.length > 0 ||
      files.length > 0 ||
      notes.length > 0 ||
      quotes.length > 0)
  const clearParts = (): void => {
    setNotes([])
    setQuotes([])
    setQuoteOpen(null)
  }
  const send = (): void => {
    if (!canSend) return
    if (voice?.state.kind === 'recording') {
      voiceAt.current = null // what's in the box is what's sent
      voice.cancel()
    }
    // Cleared first: a send may carry the chat on under a new id, which takes the draft along.
    saver?.clear()
    onSend(withNotes(withAttachments(text.trim(), files)), images)
    nav.current = NOT_BROWSING
    // Ctrl+Z right after sending puts the draft's text back.
    note('')
    setText('')
    setImages([])
    setFiles([])
    clearParts()
  }

  useImperativeHandle(handle, () => ({
    add: (more) => {
      const next = addToDraft(text, more)
      nav.current = NOT_BROWSING
      note(next)
      setText(next)
      setCaret(next.length)
      // An added `@path` is complete: no menu over it.
      setDismissed(next)
      placeCaret.current = { text: next, at: next.length, focus: true }
      if (next === text) ref.current?.focus()
    },
    queue: (when) => {
      if (!text.trim() || !sendLater) return
      sendLater.onQueue(withNotes(text), when)
      note('')
      setText('')
      clearParts()
    },
    focus: () => ref.current?.focus({ preventScroll: true }),
    text: () => (text.trim() ? withNotes(text) : '')
  }))
  const hasText = text.trim().length > 0
  useEffect(() => onDraft?.(hasText), [hasText, onDraft])

  const openStash = (): void => {
    const box = ref.current?.closest('.cc-box')?.getBoundingClientRect()
    if (!box) return
    setStash({
      at: { x: box.left, y: box.top - 6 },
      width: Math.min(box.width, 420),
      items: readStash(localStore())
    })
  }
  const closeStash = (): void => {
    setStash(null)
    ref.current?.focus({ preventScroll: true })
  }
  const unstash = (item: Stashed): void => {
    const got = takeStash(localStore(), item.id)
    setStash(null)
    if (!got) return
    // The box was empty when the list opened; anything typed since stays before it.
    const next = text.trim() ? `${text}\n\n${got.text}` : got.text
    nav.current = NOT_BROWSING
    note(next)
    setText(next)
    setCaret(next.length)
    setDismissed(next)
    placeCaret.current = { text: next, at: next.length, focus: true }
  }

  const attach = (add: ChatPickResult): void => {
    setImages((cur) => [...cur, ...add.images].slice(0, CHAT_IMAGES_MAX))
    setFiles((cur) => [...new Set([...cur, ...add.files])].slice(0, CHAT_FILES_MAX))
  }

  // Dropped images are read here, like a paste; other files (and too-big images) go as paths.
  const takeDropped = (dropped: File[]): void => {
    void Promise.all(
      dropped.map(async (f) => ({ image: await readImage(f), path: filePath?.(f) ?? '' }))
    ).then((read) =>
      attach({
        images: read.flatMap((r) => (r.image ? [r.image] : [])),
        files: read.flatMap((r) => (!r.image && r.path ? [r.path] : []))
      })
    )
  }

  // The whole chat takes them, not only the box (#175).
  const takeRef = useRef(takeDropped)
  useEffect(() => {
    takeRef.current = takeDropped
  })
  useEffect(() => {
    const root = ref.current?.closest<HTMLElement>('.chat')
    if (!root) return
    const show = (on: boolean): void => {
      root.classList.toggle('filed', on)
    }
    const over = (e: globalThis.DragEvent): void => {
      if (!e.dataTransfer?.types.includes('Files')) return
      e.preventDefault()
      e.dataTransfer.dropEffect = 'copy'
      show(true)
    }
    const leave = (e: globalThis.DragEvent): void => {
      if (!root.contains(e.relatedTarget as Node | null)) show(false)
    }
    const drop = (e: globalThis.DragEvent): void => {
      show(false)
      const files = [...(e.dataTransfer?.files ?? [])]
      if (!files.length) return
      e.preventDefault()
      takeRef.current(files)
    }
    root.addEventListener('dragover', over)
    root.addEventListener('dragleave', leave)
    root.addEventListener('drop', drop)
    return () => {
      show(false)
      root.removeEventListener('dragover', over)
      root.removeEventListener('dragleave', leave)
      root.removeEventListener('drop', drop)
    }
  }, [])

  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>): void => {
    const files = [...e.clipboardData.items]
      .filter((it) => it.kind === 'file' && it.type.startsWith('image/'))
      .map((it) => it.getAsFile())
      .filter((f): f is File => !!f)
    if (!files.length) return
    e.preventDefault()
    void Promise.all(files.map(readImage)).then((read) =>
      setImages((cur) =>
        [...cur, ...read.filter((x): x is ChatImage => !!x)].slice(0, CHAT_IMAGES_MAX)
      )
    )
  }

  return (
    <div className={`cc${busy ? ' busy' : ''}${waiting ? ' wait' : ''}`}>
      {open ? (
        <SlashMenu
          id={listId}
          items={items}
          active={active}
          query={query ?? ''}
          sigil={mention ? '$' : at ? '@' : '/'}
          onPick={pick}
          onHover={setActive}
        />
      ) : null}
      <div className={`cc-box${recUi ? ' listening' : ''}`}>
        {quotes.length ? (
          // Quotes the message replies to (#164, #184): cards in a row, the whole text on a click.
          <>
            <div className="cc-quotes" aria-label="Quoted">
              {quotes.map((q, i) => (
                <div key={i} className={`cc-quote${quoteOpen === i ? ' open' : ''}`}>
                  <button
                    className="cc-quote-t"
                    aria-expanded={quoteOpen === i}
                    title={quoteOpen === i ? 'Show less' : 'Show all'}
                    onClick={() => setQuoteOpen(quoteOpen === i ? null : i)}
                  >
                    <span className="cc-quote-body">{q.text}</span>
                    <span className="cc-quote-hd">
                      <IconQuote small />
                      Selection
                      {q.trimmed ? <span className="cc-quote-cut">· trimmed</span> : null}
                    </span>
                  </button>
                  <button
                    className="cc-quote-x"
                    aria-label={`Remove quote ${i + 1}`}
                    onClick={() => {
                      setQuotes(quotes.filter((_, j) => j !== i))
                      setQuoteOpen(null)
                      ref.current?.focus()
                    }}
                  >
                    <IconClose small />
                  </button>
                </div>
              ))}
            </div>
            {quoteOpen !== null && quotes[quoteOpen] ? (
              <div className="cc-quote-full" role="region" aria-label="Quoted text">
                {quotes[quoteOpen].text}
              </div>
            ) : null}
          </>
        ) : null}
        {notes.length ? (
          <div className="cc-files" aria-label="Attached reports">
            {notes.map((n, i) => (
              <span key={i} className="cc-file" title={n.text}>
                <IconGlobe small />
                <span>{n.label}</span>
                <button
                  aria-label={`Remove ${n.label}`}
                  onClick={() => setNotes(notes.filter((_, j) => j !== i))}
                >
                  <IconClose small />
                </button>
              </span>
            ))}
          </div>
        ) : null}
        {files.length ? (
          <div className="cc-files" aria-label="Attached files">
            {files.map((f) => (
              <span key={f} className="cc-file" title={f}>
                <IconFile small />
                <span>{baseName(f)}</span>
                <button
                  aria-label={`Remove ${baseName(f)}`}
                  onClick={() => setFiles(files.filter((x) => x !== f))}
                >
                  <IconClose small />
                </button>
              </span>
            ))}
          </div>
        ) : null}
        {images.length ? (
          <div className="cc-imgs">
            {images.map((img, i) => (
              <div key={i} className="cc-img">
                <button
                  className="cc-img-open"
                  aria-label={`Preview image ${i + 1} of ${images.length}`}
                  onClick={() => setPreview(i)}
                >
                  <img
                    src={`data:${img.mediaType};base64,${img.data}`}
                    alt={`Pasted image ${i + 1}`}
                    draggable={false}
                  />
                </button>
                <button
                  className="cc-img-x"
                  aria-label="Remove image"
                  onClick={() => setImages(images.filter((_, j) => j !== i))}
                >
                  <IconClose small />
                </button>
              </div>
            ))}
          </div>
        ) : null}
        {preview !== null && images.length ? (
          <ImageViewer
            images={images.map((img) => `data:${img.mediaType};base64,${img.data}`)}
            at={Math.min(preview, images.length - 1)}
            onMove={setPreview}
            onClose={() => setPreview(null)}
          />
        ) : null}
        {voice && (vs === 'offer' || vs === 'downloading' || vs === 'error') ? (
          <div className={`cc-voice ${vs}`} role="status" aria-live="polite">
            {voice.state.kind === 'offer' ? (
              <>
                <span>
                  Voice typing runs on this computer and needs a speech model, downloaded once (
                  {megabytes(voice.state.bytes)}).
                </span>
                <button className="btn sm pri" onClick={voice.download}>
                  Download
                </button>
                <button className="btn sm gh" onClick={voice.cancel}>
                  Not now
                </button>
              </>
            ) : voice.state.kind === 'downloading' ? (
              <>
                <span>
                  Downloading the speech model… {percent(voice.state.done, voice.state.total)}%
                </span>
                <span className="cc-voice-bar" aria-hidden="true">
                  <i style={{ width: `${percent(voice.state.done, voice.state.total)}%` }} />
                </span>
                <button className="btn sm gh" onClick={voice.cancel}>
                  Cancel
                </button>
              </>
            ) : voice.state.kind === 'error' ? (
              <>
                <span className="cc-voice-err">{voice.state.message}</span>
                {/microphone/i.test(voice.state.message) ? (
                  <button className="btn sm gh" onClick={() => openSettings('chat')}>
                    Settings
                  </button>
                ) : null}
                <button className="btn sm gh" onClick={voice.cancel}>
                  Dismiss
                </button>
              </>
            ) : null}
          </div>
        ) : null}
        <textarea
          ref={ref}
          rows={1}
          value={text}
          placeholder={ready ? placeholder : 'Starting…'}
          aria-label="Message"
          // The box changes once, on ✓: typing meanwhile would be lost under the recorder.
          readOnly={recUi}
          spellCheck
          role={menus ? 'combobox' : undefined}
          aria-expanded={menus ? open : undefined}
          aria-controls={open ? listId : undefined}
          aria-autocomplete={menus ? 'list' : undefined}
          aria-activedescendant={open && items.length ? slashOptionId(listId, active) : undefined}
          onChange={(e) => {
            nav.current = NOT_BROWSING
            const input = e.nativeEvent as InputEvent
            note(e.target.value, editKind(input.inputType), endsWord(input.inputType, input.data))
            setText(e.target.value)
            setCaret(e.target.selectionStart)
            sel.current = { start: e.target.selectionStart, end: e.target.selectionEnd }
          }}
          onSelect={syncCaret}
          onPaste={onPaste}
          onKeyDown={(e) => {
            // The voice shortcut (Ctrl+Shift+M, ⌘⇧M by default): start, or done.
            if (voice && isCommandKey('voice', e, 'chat', IS_MAC)) {
              e.preventDefault()
              voice.toggle()
              return
            }
            if (voice && vs === 'transcribing') {
              e.preventDefault()
              return
            }
            if (voice && vs !== 'idle') {
              if (e.key === 'Escape') {
                e.preventDefault()
                e.stopPropagation()
                voice.cancel()
                return
              }
              // Enter while listening writes it down; it doesn't send the message.
              if (listening && e.key === 'Enter' && !e.nativeEvent.isComposing) {
                e.preventDefault()
                voice.toggle()
                return
              }
            }
            // Prompt stash: the text set aside, or with an empty box, the list to take one back.
            if (isCommandKey('stash', e, 'chat', IS_MAC) && !recUi && !e.nativeEvent.isComposing) {
              e.preventDefault()
              e.stopPropagation()
              if (text.trim()) {
                pushStash(localStore(), text)
                nav.current = NOT_BROWSING
                note('')
                setText('')
              } else openStash()
              return
            }
            // Undo / redo (#187): the box's own steps; never the browser's, nor a shortcut's.
            if (isUndoKey(e, IS_MAC) || isRedoKey(e, IS_MAC)) {
              e.preventDefault()
              e.stopPropagation()
              if (!recUi) undoRedo(isRedoKey(e, IS_MAC))
              return
            }
            if (open && items.length && !e.nativeEvent.isComposing) {
              const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
              if (step) {
                e.preventDefault()
                setActive((active + step + items.length) % items.length)
                return
              }
              if ((e.key === 'Enter' && !e.shiftKey) || e.key === 'Tab') {
                e.preventDefault()
                pick(items[active]!)
                return
              }
            }
            if (
              (e.key === 'ArrowUp' || e.key === 'ArrowDown') &&
              !open &&
              !e.shiftKey &&
              !e.altKey &&
              !e.ctrlKey &&
              !e.metaKey &&
              !e.nativeEvent.isComposing &&
              recall(e.key === 'ArrowUp' ? -1 : 1, e.currentTarget)
            ) {
              e.preventDefault()
              return
            }
            if (
              e.key === 'ArrowDown' &&
              !text &&
              !open &&
              !e.shiftKey &&
              !e.altKey &&
              !e.ctrlKey &&
              !e.metaKey &&
              !e.nativeEvent.isComposing &&
              onDown?.()
            ) {
              e.preventDefault()
              return
            }
            if (e.key === 'Tab' && e.shiftKey && onCycleMode && !open) {
              e.preventDefault()
              onCycleMode()
              return
            }
            if (open && e.key === 'Escape') {
              e.preventDefault()
              e.stopPropagation()
              setDismissed(text)
              return
            }
            if (e.key === 'Enter' && !e.nativeEvent.isComposing && sends(e)) {
              e.preventDefault()
              send()
            } else if (e.key === 'Escape' && busy) {
              e.preventDefault()
              onStop()
            }
          }}
        />
        <div className="cc-row">
          <div className="cc-meta">{model}</div>
          <div className="cc-folder">
            {meta.filter(Boolean).map((m) => (
              <span key={m} title={m}>
                {m}
              </span>
            ))}
          </div>
          {onPickFiles ? (
            <button
              className="cc-btn attach"
              aria-label="Attach files"
              title="Attach files (or drop them here)"
              onClick={() => void onPickFiles().then((r) => r && attach(r))}
            >
              <IconPaperclip small />
            </button>
          ) : null}
          {busy ? (
            <button
              className="cc-btn stop"
              aria-label="Stop (Esc)"
              title="Stop (Esc)"
              onClick={onStop}
            >
              <IconStop small />
            </button>
          ) : null}
          {sendLater ? (
            <button
              className={`cc-btn later${laterMenu || laterAt !== null ? ' on' : ''}`}
              aria-label="Send later"
              title="Send later"
              aria-haspopup="menu"
              disabled={!text.trim()}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                setLaterMenu({ x: r.right - 280, y: r.top - 6 })
              }}
            >
              <IconClock small />
            </button>
          ) : null}
          {onRace ? (
            <button
              className="cc-btn race"
              aria-label="Race this prompt…"
              title="Race this prompt: send it to several agents, each on its own branch, and keep the best"
              disabled={!text.trim()}
              onClick={() => onRace(withNotes(text))}
            >
              <IconRace small />
            </button>
          ) : null}
          {voice ? (
            <button
              className={`cc-btn mic${listening ? ' on' : ''}${vs === 'transcribing' ? ' wait' : ''}`}
              aria-label={listening ? 'Stop voice typing' : 'Voice typing'}
              aria-pressed={listening}
              title={`Voice typing (${SHORTCUT_HINT.voice}): speak, then ✓ to write it in the box`}
              disabled={vs === 'transcribing' || vs === 'downloading'}
              style={listening ? { ['--lvl' as string]: Math.min(1, voice.level * 4) } : undefined}
              onClick={voice.toggle}
            >
              <span className="mic-i">
                <IconMic small />
              </span>
              <span className="mic-stop" aria-hidden="true" />
            </button>
          ) : null}
          <button
            className="cc-btn send"
            aria-label="Send (Enter)"
            title={busy && !steer ? 'Queue message (Enter)' : 'Send (Enter)'}
            disabled={!canSend}
            onClick={send}
          >
            <IconArrowUp small />
          </button>
        </div>
        {voice && recUi && voice.state.kind !== 'idle' ? (
          <VoiceRecorder
            since={voice.state.kind === 'recording' ? voice.state.since : 0}
            level={voice.level}
            live={live}
            transcribing={vs === 'transcribing'}
            onCancel={voice.cancel}
            onDone={voice.toggle}
          />
        ) : null}
      </div>
      {stash ? (
        <StashMenu
          at={stash.at}
          width={stash.width}
          items={stash.items}
          onPick={unstash}
          onDrop={(item) => setStash({ ...stash, items: dropStash(localStore(), item.id) })}
          onClose={closeStash}
        />
      ) : null}
      {laterMenu && sendLater ? (
        <ContextMenu
          at={laterMenu}
          above
          width={280}
          label="Send later"
          onClose={() => setLaterMenu(null)}
          items={(() => {
            // eslint-disable-next-line react-hooks/purity -- picked times are relative to the click
            const now = Date.now()
            const tomorrow = new Date(now)
            tomorrow.setDate(tomorrow.getDate() + 1)
            tomorrow.setHours(9, 0, 0, 0)
            const queue = (when: number | 'reset') => () => {
              sendLater.onQueue(withNotes(text), when)
              setText('')
              clearParts()
            }
            return [
              ...(sendLater.reset
                ? [
                    {
                      label: sendLater.reset.label,
                      kbd: sendLater.reset.hint,
                      onSelect: queue('reset')
                    }
                  ]
                : []),
              {
                label: 'In 1 hour',
                kbd: hm(now + 3600_000),
                divider: !!sendLater.reset,
                onSelect: queue(now + 3600_000)
              },
              { label: 'Tomorrow morning', kbd: '09:00', onSelect: queue(tomorrow.getTime()) },
              { label: 'At a time…', onSelect: () => setLaterAt(toLocal(now + 3600_000)) }
            ]
          })()}
        />
      ) : null}
      {laterAt !== null && sendLater ? (
        <form
          className="cc-later"
          onSubmit={(e) => {
            e.preventDefault()
            const t = new Date(laterAt).getTime()
            if (!Number.isFinite(t) || !text.trim()) return
            sendLater.onQueue(withNotes(text), t)
            note('')
            setText('')
            clearParts()
            setLaterAt(null)
          }}
        >
          <span>Send at</span>
          <input
            type="datetime-local"
            className="inpt sans"
            aria-label="Send at"
            value={laterAt}
            autoFocus
            onChange={(e) => setLaterAt(e.target.value)}
          />
          <button type="button" className="btn gh" onClick={() => setLaterAt(null)}>
            Cancel
          </button>
          <button type="submit" className="btn" disabled={!text.trim()}>
            Queue
          </button>
        </form>
      ) : null}
    </div>
  )
}
