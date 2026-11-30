import { useState } from 'react'
import { useActions, useApp } from '../app/services'
import { IconSearch } from './icons'
import { Select } from './Select'
import type { SettingsPageId } from '../lib/settings-page'
import { useSettingsPages, type SettingsPage } from './settings/pages'
import type { Item } from './settings/rows'

const found = (q: string, p: SettingsPage, it: Item): boolean =>
  `${it.title} ${it.words ?? ''} ${p.label}`.toLowerCase().includes(q)

/** Every page's rows that match, in place, grouped by page (#174). */
function Results({
  query,
  pages,
  onOpen
}: {
  query: string
  pages: readonly SettingsPage[]
  onOpen: (id: SettingsPageId) => void
}) {
  const q = query.trim().toLowerCase()
  const hits = pages
    .map((page) => ({
      page,
      items: (page.sections ?? []).flatMap((s) => s.items).filter((it) => found(q, page, it)),
      self: !!page.View && `${page.label} ${page.desc}`.toLowerCase().includes(q)
    }))
    .filter((h) => h.items.length || h.self)
  if (!hits.length)
    return <p className="set-none">No setting matches. Try “font”, “limit” or “shell”.</p>
  return (
    <>
      {hits.map(({ page, items }) => (
        <section key={page.id} className="set-sec" aria-label={page.label}>
          <div className="set-h3">
            <h3>{page.label}</h3>
            <button className="btn gh" onClick={() => onOpen(page.id)}>
              Open
            </button>
          </div>
          {items.map((it) => (
            <it.Row key={it.title} />
          ))}
        </section>
      ))}
    </>
  )
}

/** Settings (#174): pages in groups, search over all of them. Accounts, MCP servers and Mods
 * are pages here too, under their own views. */
export function SettingsView() {
  const actions = useActions()
  const pages = useSettingsPages()
  const view = useApp((s) => s.view)
  const saved = useApp((s) => s.settingsPage)
  const [query, setQuery] = useState('')
  const own = view === 'accounts' || view === 'mods' || view === 'mcp' ? view : saved
  const page = pages.find((p) => p.id === own) ?? pages.find((p) => p.id === 'general')!
  const searching = query.trim() !== ''

  const open = (id: SettingsPageId): void => {
    setQuery('')
    actions.openSettings(id)
  }
  const step = (key: string): SettingsPage | undefined => {
    const at = pages.indexOf(page)
    switch (key) {
      case 'ArrowDown':
      case 'ArrowRight':
        return pages[(at + 1) % pages.length]
      case 'ArrowUp':
      case 'ArrowLeft':
        return pages[(at - 1 + pages.length) % pages.length]
      case 'Home':
        return pages[0]
      case 'End':
        return pages[pages.length - 1]
    }
    return undefined
  }

  return (
    <div className="page set-page">
      <div className="set-nav">
        <label className="set-find">
          <IconSearch small />
          <input
            type="search"
            value={query}
            placeholder="Search settings"
            aria-label="Search settings"
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Escape' && query) {
                e.stopPropagation()
                setQuery('')
              }
            }}
          />
        </label>
        <div className="set-pick">
          <Select
            label="Settings section"
            value={page.id}
            options={pages.map((p) => ({ value: p.id, label: p.label }))}
            onChange={(id) => open(id as SettingsPageId)}
          />
        </div>
        <div
          className="set-tabs"
          role="tablist"
          aria-label="Settings sections"
          aria-orientation="vertical"
        >
          {pages.map((p, i) => (
            <div key={p.id} role="presentation">
              {p.group && p.group !== pages[i - 1]?.group ? (
                <div className="set-grp" role="presentation">
                  {p.group}
                </div>
              ) : null}
              <button
                role="tab"
                id={`settings-tab-${p.id}`}
                aria-controls="settings-panel"
                aria-selected={!searching && p.id === page.id}
                tabIndex={p.id === page.id ? 0 : -1}
                className={`set-tab${!searching && p.id === page.id ? ' on' : ''}`}
                onClick={() => open(p.id)}
                onKeyDown={(e) => {
                  const to = step(e.key)
                  if (!to) return
                  e.preventDefault()
                  open(to.id)
                  document.getElementById(`settings-tab-${to.id}`)?.focus()
                }}
              >
                <p.icon small />
                {p.label}
              </button>
            </div>
          ))}
        </div>
      </div>
      {page.View && !searching ? (
        <div
          className="set-view"
          id="settings-panel"
          role="tabpanel"
          aria-label={page.label}
          key={page.id}
        >
          <page.View />
        </div>
      ) : (
        <div
          className={`set${page.id === 'about' && !searching ? ' set-about' : ''}`}
          id="settings-panel"
          role="tabpanel"
          aria-label={searching ? 'Search results' : page.label}
          key={searching ? 'search' : page.id}
        >
          <h2 className="set-title">{searching ? 'Search' : page.label}</h2>
          {searching ? null : <p className="set-lead">{page.desc}</p>}
          {searching ? (
            <Results query={query} pages={pages} onOpen={open} />
          ) : (
            (page.sections ?? []).map((sec, i) => (
              <section key={sec.title ?? i} className="set-sec">
                {sec.title ? <h3>{sec.title}</h3> : null}
                {sec.items.map((it) => (
                  <it.Row key={it.title} />
                ))}
              </section>
            ))
          )}
        </div>
      )}
    </div>
  )
}
