// The Changes panel's review views: the split view's rows, the issue search and prompt, and the
// Electron twin of review.rs (gh JSON parsing, argv, branch diff) with fake runners.
import { describe, expect, it } from 'vitest'
import type { GitRunner } from '../../src/main/git'
import {
  branchDiff,
  githubRepo,
  issueList,
  issueView,
  parseIssueList,
  parseIssueView,
  parsePrView,
  prView,
  safeUrl
} from '../../src/main/git-review'
import { parsePatch, splitRows } from '../../src/renderer/lib/diff'
import {
  checkSummary,
  filterIssues,
  ghNote,
  issuePrompt,
  stateWords
} from '../../src/renderer/lib/gh-review'
import type { IssueRow } from '../../src/shared/ipc-contract'

const PATCH = [
  'diff --git a/a.txt b/a.txt',
  '--- a/a.txt',
  '+++ b/a.txt',
  '@@ -1,4 +1,5 @@',
  ' one',
  '-two',
  '-three',
  '+TWO',
  ' four',
  '+five',
  '+six',
  ' seven',
  '\\ No newline at end of file',
  ''
].join('\n')

describe('split view', () => {
  it('lines a run of removals up beside the additions that replace it', () => {
    const rows = splitRows(parsePatch(PATCH)[0]!.lines)
    const show = rows.map((r) =>
      r.kind === 'pair'
        ? [
            r.left ? `${r.left.n}${r.left.changed ? '-' : ' '}${r.left.text}` : '',
            r.right ? `${r.right.n}${r.right.changed ? '+' : ' '}${r.right.text}` : ''
          ]
        : r.kind
    )
    expect(show).toEqual([
      'hunk',
      ['1 one', '1 one'],
      ['2-two', '2+TWO'],
      ['3-three', ''],
      ['4 four', '3 four'],
      ['', '4+five'],
      ['', '5+six'],
      ['5 seven', '6 seven'],
      'meta'
    ])
  })

  it('a deleted or new file is one side only', () => {
    const added = parsePatch(
      'diff --git a/n b/n\nnew file mode 100644\n--- /dev/null\n+++ b/n\n@@ -0,0 +1,2 @@\n+a\n+b\n'
    )[0]!
    const rows = splitRows(added.lines).filter((r) => r.kind === 'pair')
    expect(rows.every((r) => r.kind === 'pair' && r.left === null && r.right?.changed)).toBe(true)
    expect(rows.map((r) => (r.kind === 'pair' ? r.right?.n : 0))).toEqual([1, 2])
  })
})

const issues: IssueRow[] = [
  {
    number: 7,
    title: 'Crash on start',
    labels: ['bug'],
    author: 'dee',
    updatedAt: '',
    url: 'https://github.com/a/b/issues/7'
  },
  {
    number: 12,
    title: 'Docs for setup',
    labels: ['docs', 'good first issue'],
    author: 'ann',
    updatedAt: '',
    url: ''
  }
]

describe('issues', () => {
  it('searches number, title, labels and author, every word', () => {
    expect(filterIssues(issues, '').map((i) => i.number)).toEqual([7, 12])
    expect(filterIssues(issues, 'CRASH').map((i) => i.number)).toEqual([7])
    expect(filterIssues(issues, '#12').map((i) => i.number)).toEqual([12])
    expect(filterIssues(issues, 'first docs').map((i) => i.number)).toEqual([12])
    expect(filterIssues(issues, 'ann crash')).toEqual([])
  })

  it('puts the issue into the new chat’s prompt', () => {
    expect(
      issuePrompt({ number: 7, title: 'Crash', body: ' Steps\n', url: 'https://github.com/a/b/7' })
    ).toBe('Work on issue #7: Crash\n\nSteps\n\nhttps://github.com/a/b/7')
    expect(issuePrompt({ number: 1, title: 'T', body: '', url: '' })).toBe('Work on issue #1: T')
  })

  it('words for states and checks', () => {
    expect(stateWords('changes-requested')).toBe('Changes requested')
    expect(checkSummary([{ state: 'pass' }, { state: 'fail' }, { state: 'pass' }])).toBe(
      '1 failed · 2 passed'
    )
    expect(ghNote('ready', 'issues')).toBeNull()
    expect(ghNote('missing', 'issues')).toMatch(/gh isn’t installed/)
  })
})

const PR = JSON.stringify({
  number: 42,
  title: 'Add\tthing',
  body: 'Why\u0007',
  state: 'OPEN',
  isDraft: true,
  url: 'https://github.com/acme/app/pull/42',
  headRefName: 'feat/x',
  baseRefName: 'main',
  reviewDecision: 'CHANGES_REQUESTED',
  mergeable: 'CONFLICTING',
  statusCheckRollup: [
    {
      __typename: 'CheckRun',
      name: 'test',
      status: 'COMPLETED',
      conclusion: 'SUCCESS',
      detailsUrl: 'https://github.com/x'
    },
    { __typename: 'CheckRun', name: 'e2e', status: 'IN_PROGRESS', detailsUrl: 'javascript:x' },
    {
      __typename: 'StatusContext',
      context: 'ci',
      state: 'ERROR',
      targetUrl: 'https://ci.example/1'
    }
  ],
  reviews: [{ author: { login: 'bob' }, state: 'APPROVED', body: '', submittedAt: 'x y' }],
  comments: [{ author: { login: 'cy' }, body: 'ok', createdAt: '2026-12-02T08:30:00Z' }]
})

describe('gh JSON (Electron twin of review.rs)', () => {
  it('reads a pull request, keeping only safe links', () => {
    const pr = parsePrView(PR)
    expect(pr).toMatchObject({
      number: 42,
      title: 'Add thing',
      body: 'Why',
      state: 'draft',
      reviewDecision: 'changes-requested',
      mergeable: 'conflicting'
    })
    expect(pr.checks).toEqual([
      { name: 'test', state: 'pass', url: 'https://github.com/x' },
      { name: 'e2e', state: 'pending', url: null },
      { name: 'ci', state: 'fail', url: 'https://ci.example/1' }
    ])
    expect(pr.reviews[0]).toEqual({ author: 'bob', state: 'approved', body: '', at: '' })
    expect(
      parsePrView('{"number":1,"state":"MERGED","url":"https://evil.example/pull/1"}')
    ).toMatchObject({ state: 'merged', url: '' })
    expect(() => parsePrView('nope')).toThrow()
  })

  it('reads issues', () => {
    expect(
      parseIssueList(
        '[{"number":3,"title":"Bug","labels":[{"name":"bug"}],"author":{"login":"a"},"updatedAt":"2026-12-01T00:00:00Z","url":"https://github.com/a/b/issues/3"},{"title":"x"}]'
      )
    ).toEqual([
      {
        number: 3,
        title: 'Bug',
        labels: ['bug'],
        author: 'a',
        updatedAt: '2026-12-01T00:00:00Z',
        url: 'https://github.com/a/b/issues/3'
      }
    ])
    expect(parseIssueView('{"number":3,"body":"b","comments":[]}')).toMatchObject({
      number: 3,
      body: 'b'
    })
    expect(safeUrl('https://github.com/a', true)).toBe('https://github.com/a')
    expect(safeUrl('https://github.com.evil/a', true)).toBeNull()
    expect(githubRepo('git@github.com:acme/app.git')).toBe('acme/app')
    expect(githubRepo('https://gitlab.com/acme/app')).toBeNull()
  })
})

const git =
  (url: string): GitRunner =>
  async (args) => {
    if (args[0] === 'rev-parse') return 'feat/x\n'
    if (args[0] === 'remote') return args.length === 1 ? 'origin\n' : `${url}\n`
    if (args[0] === 'for-each-ref') return 'refs/remotes/origin/HEAD\nrefs/remotes/origin/main\n'
    if (args[0] === 'symbolic-ref') return 'refs/remotes/origin/main\n'
    if (args[0] === 'merge-base') return 'abc1234\n'
    if (args[0] === 'diff') return `ARGS ${args.join(' ')}`
    return ''
  }

describe('gh and branch runs', () => {
  it('asks gh with our repo and the branch as argv words', async () => {
    const seen: string[][] = []
    const gh: GitRunner = async (args) => {
      seen.push(args)
      if (args[0] === 'pr') return PR
      if (args[1] === 'list') return '[]'
      return '{"number":5}'
    }
    const g = git('https://github.com/acme/app.git')
    expect(await prView(g, gh, '/r')).toMatchObject({ ok: true, gh: 'ready', pr: { number: 42 } })
    expect(seen.at(-1)!.slice(0, 3)).toEqual(['pr', 'view', '--repo=acme/app'])
    expect(seen.at(-1)!.slice(-2)).toEqual(['--', 'feat/x'])
    expect(await issueList(g, gh, '/r', 'closed')).toEqual({ ok: true, gh: 'ready', issues: [] })
    expect(seen.at(-1)).toContain('--state=closed')
    expect(await issueView(g, gh, '/r', 5)).toMatchObject({ ok: true, issue: { number: 5 } })
    expect(seen.at(-1)!.slice(0, 3)).toEqual(['issue', 'view', '5'])
  })

  it('says why gh was not asked, and when there is no pull request', async () => {
    const none: GitRunner = async (args) => {
      if (args[0] === 'auth') return ''
      throw Object.assign(new Error('x'), { stderr: 'no pull requests found for branch "x"' })
    }
    const g = git('https://github.com/acme/app')
    expect(await prView(g, none, '/r')).toEqual({ ok: true, gh: 'ready', pr: null })
    const missing: GitRunner = () =>
      Promise.reject(Object.assign(new Error('spawn gh ENOENT'), { code: 'ENOENT' }))
    expect(await issueList(g, missing, '/r', 'open')).toMatchObject({ gh: 'missing' })
    let asked = false
    const gh: GitRunner = async () => {
      asked = true
      return ''
    }
    expect(await prView(git('https://gitlab.com/acme/app'), gh, '/r')).toMatchObject({
      gh: 'not-github'
    })
    expect(asked).toBe(false)
  })

  it('diffs the branch against its merge-base with the default branch', async () => {
    const r = await branchDiff(git('https://github.com/acme/app'), '/r', true)
    expect(r).toMatchObject({ ok: true, base: 'origin/main', live: true, at: null })
    if (r.ok) expect(r.patch).toMatch(/^ARGS diff .* -w abc1234 --$/)
  })
})
