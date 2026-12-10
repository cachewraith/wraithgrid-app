// Pull requests made in the app this session, by folder and branch: the Changes panel's button
// then views it, and a sidebar card shows its number. In memory only.
const urls = new Map<string, string>()
const key = (cwd: string, branch: string): string => `${cwd}\n${branch}`

export function rememberPr(cwd: string, branch: string, url: string): void {
  urls.set(key(cwd, branch), url)
}

export function knownPrUrl(cwd: string, branch: string): string | undefined {
  return urls.get(key(cwd, branch))
}

/** The number at the end of a pull request's link (`…/pull/42`), or null. */
export function prNumberOf(url: string | undefined): number | null {
  const m = url ? /\/pull\/(\d{1,9})(?:[/?#]|$)/.exec(url) : null
  return m ? Number(m[1]) : null
}

export function knownPrNumber(cwd: string, branch: string | null): number | null {
  return branch ? prNumberOf(knownPrUrl(cwd, branch)) : null
}
