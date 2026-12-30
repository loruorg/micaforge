/** The format of llmstxt.org: one H1, a summary in a quote, then H2 sections with lists of links. */
export interface LlmsDraft {
  name: string;
  summary: string;
  /** One page on each line: `Title | URL | note`. A line that starts with `#` opens a section. */
  pages: string;
}

export function writeLlms({ name, summary, pages }: LlmsDraft): string {
  const lines = [`# ${name.trim() || "Your site"}`, ""];
  if (summary.trim()) lines.push(`> ${summary.trim().replace(/\s+/g, " ")}`, "");
  let open = false;
  for (const raw of pages.split("\n")) {
    const line = raw.trim();
    if (!line) continue;
    if (line.startsWith("#")) {
      if (open) lines.push("");
      lines.push(`## ${line.replace(/^#+\s*/, "")}`, "");
      open = true;
      continue;
    }
    if (!open) {
      lines.push("## Pages", "");
      open = true;
    }
    const [title = "", url = "", note = ""] = line.split("|").map((p) => p.trim());
    lines.push(`- [${title}](${url})${note ? `: ${note}` : ""}`);
  }
  return `${lines.join("\n").trimEnd()}\n`;
}

/** What is wrong with a file, in the order of the file. An empty list is a good file. */
export function checkLlms(text: string): string[] {
  const problems: string[] = [];
  const lines = text.split(/\r\n|\r|\n/);
  const first = lines.find((l) => l.trim() !== "") ?? "";
  if (/^\s*</.test(first)) return ["This is HTML. An llms.txt is a Markdown file."];
  if (!/^# \S/.test(first)) problems.push('The first line must be the name of the site as a heading: "# Name".');
  if (lines.filter((l) => /^# \S/.test(l)).length > 1) problems.push('There is more than one "# " heading. Use "## " for sections.');
  if (!lines.some((l) => /^> \S/.test(l))) problems.push('There is no summary. Add one line that starts with "> ".');
  const links = lines.flatMap((l, i) => [...l.matchAll(/^\s*[-*] \[([^\]]*)\]\(([^)]*)\)/g)].map((m) => ({ title: m[1] ?? "", url: m[2] ?? "", line: i + 1 })));
  if (links.length === 0) problems.push('There are no links. Add pages as "- [Title](https://example.com/page): what it holds".');
  for (const { title, url, line } of links) {
    if (!title.trim()) problems.push(`Line ${line}: the link has no title.`);
    if (!/^https?:\/\/[^\s/]+\.[^\s/]+/.test(url)) problems.push(`Line ${line}: "${url}" is not a full address. Start it with https://.`);
  }
  if (new TextEncoder().encode(text).byteLength > 100_000) problems.push("The file is larger than 100 KB. An assistant reads it whole, so keep the pages that matter.");
  return problems;
}
