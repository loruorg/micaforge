/**
 * robots.txt as RFC 9309 reads it: a crawler obeys the groups that name it, or the `*` groups when
 * none does. The longest matching path wins, and Allow wins a tie.
 */
export interface Rule {
  allow: boolean;
  path: string;
  /** The line in the file, from 1. */
  line: number;
}
export interface Group {
  agents: string[];
  rules: Rule[];
}
export type Verdict = "allowed" | "partly" | "blocked";
export interface Answer {
  verdict: Verdict;
  /** The crawler has a group with its own name. */
  named: boolean;
  /** The rule that decides about the home page. */
  rule?: Rule;
  /** How many paths the rules keep the crawler out of. */
  blockedPaths: string[];
}

export function parseRobots(text: string): Group[] {
  const groups: Group[] = [];
  let group: Group | undefined;
  let inAgents = false;
  text.split(/\r\n|\r|\n/).forEach((raw, i) => {
    const line = raw.replace(/#.*/, "").trim();
    const colon = line.indexOf(":");
    if (colon < 0) return;
    const key = line.slice(0, colon).trim().toLowerCase();
    const value = line.slice(colon + 1).trim();
    if (key === "user-agent") {
      if (!group || !inAgents) groups.push((group = { agents: [], rules: [] }));
      group.agents.push(value.toLowerCase());
      inAgents = true;
    } else if (key === "allow" || key === "disallow") {
      inAgents = false;
      group?.rules.push({ allow: key === "allow", path: value, line: i + 1 });
    }
  });
  return groups;
}

/** The name in a `User-agent` line without a version: `GPTBot/1.4` names GPTBot. */
const product = (agent: string) => agent.split(/[\s/]/)[0] ?? "";

const matches = (pattern: string, path: string): boolean => {
  const end = pattern.endsWith("$");
  const source = (end ? pattern.slice(0, -1) : pattern).split("*").map((p) => p.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*");
  return new RegExp(`^${source}${end ? "$" : ""}`).test(path);
};

function decide(rules: Rule[], path: string): Rule | undefined {
  let best: Rule | undefined;
  for (const rule of rules) {
    if (rule.path === "" || !matches(rule.path, path)) continue;
    if (!best || rule.path.length > best.path.length || (rule.path.length === best.path.length && rule.allow)) best = rule;
  }
  return best;
}

export function checkCrawler(groups: Group[], name: string): Answer {
  const token = name.toLowerCase();
  const own = groups.filter((g) => g.agents.some((a) => a === token || product(a) === token));
  const rules = (own.length > 0 ? own : groups.filter((g) => g.agents.includes("*"))).flatMap((g) => g.rules);
  const rule = decide(rules, "/");
  const blockedPaths = rules.filter((r) => !r.allow && r.path !== "").map((r) => r.path);
  const verdict: Verdict = rule && !rule.allow ? "blocked" : blockedPaths.length > 0 ? "partly" : "allowed";
  return { verdict, named: own.length > 0, blockedPaths, ...(rule && { rule }) };
}
