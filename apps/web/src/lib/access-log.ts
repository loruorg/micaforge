/** One request in an access log: nginx or Apache in the combined format, or Caddy's JSON. */
export interface LogHit {
  path: string;
  status: number;
  agent: string;
}

// address identity user [time] "METHOD path HTTP/x" status bytes "referrer" "user agent"
const COMBINED = /^\S+ .*?\[[^\]]+\] "(?:[A-Z]+) (\S+)[^"]*" (\d{3}) \S+ "(?:[^"\\]|\\.)*" "((?:[^"\\]|\\.)*)"/;

interface CaddyLine {
  status?: number;
  request?: { uri?: string; headers?: Record<string, string[] | undefined> };
}

export function parseLogLine(line: string): LogHit | null {
  if (line.startsWith("{")) {
    let entry: CaddyLine;
    try {
      entry = JSON.parse(line) as CaddyLine;
    } catch {
      return null;
    }
    const agent = entry.request?.headers?.["User-Agent"]?.[0];
    const uri = entry.request?.uri;
    return agent !== undefined && uri !== undefined && entry.status !== undefined ? { path: clean(uri), status: entry.status, agent } : null;
  }
  const match = COMBINED.exec(line);
  return match ? { path: clean(match[1]!), status: Number(match[2]), agent: match[3]! } : null;
}

/** The path without its query, so one page is one row. */
const clean = (uri: string) => uri.replace(/^https?:\/\/[^/]+/, "").replace(/[?#].*$/, "") || "/";

/** Finds the crawler that a user agent names. The longest token wins: `omgilibot` is not `omgili`. */
export function crawlerFinder<T extends { token: string }>(crawlers: T[]): (agent: string) => T | undefined {
  const byLength = crawlers.map((crawler) => ({ crawler, token: crawler.token.toLowerCase() })).sort((a, b) => b.token.length - a.token.length);
  return (agent) => {
    const text = agent.toLowerCase();
    return byLength.find(({ token }) => text.includes(token))?.crawler;
  };
}
