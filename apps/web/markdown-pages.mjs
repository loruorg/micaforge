// @ts-check
/**
 * Markdown copies of the built pages, for assistants and coding agents: the content of
 * `<main>` without navigation, controls and styling. `/pricing/` has its copy at
 * `/pricing.md`, and the home page at `/index.md`. The Worker (`worker/`) also sends the copy
 * to a client that asks for Markdown.
 *
 * Demo figures say nothing without their picture. `data-no-copy` and `data-nosnippet` leave
 * them out. The build fails when a public page has no copy, or one that is too long.
 */
import { readdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "ultrahtml";
import { copyPath, isPublicPage } from "./src/lib/public-pages.ts";

/** Longer pages do not fit in one read of many assistants. */
export const LIMIT = 50_000;

/**
 * @typedef {{ type: number, name: string, value: string, attributes: Record<string, string>, children: Node[] }} Node
 * @typedef {{ site: string, page: string, copies: ReadonlySet<string> }} Context
 */

/** @type {Record<string, string>} */
const NAMED = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " ", middot: "·", hellip: "…", times: "×", rarr: "→" };
/** @param {string} text */
const decode = (text) =>
  text.replace(/&(?:#(\d+)|#x([\da-f]+)|(\w+));/gi, (all, decimal, hex, name) =>
    name ? (NAMED[name] ?? all) : String.fromCodePoint(Number.parseInt(decimal ?? hex, hex ? 16 : 10)),
  );

const SKIPPED = new Set(
  "script style template button input select textarea label nav noscript canvas video audio form fieldset".split(" "),
);
const BLOCKS = new Set(
  "address article aside astro-island blockquote details div dl figcaption figure footer h1 h2 h3 h4 h5 h6 header hr li main ol p pre section table ul".split(
    " ",
  ),
);

/** @param {Node} node */
const isText = (node) => node.type === 2;
/** @param {Node} node */
const isElement = (node) => node.type === 1;
/** @param {Node} node @param {string} name */
const attribute = (node, name) =>
  node.attributes && Object.hasOwn(node.attributes, name) ? decode(String(node.attributes[name])) : undefined;
/** @param {Node} node */
const dropped = (node) =>
  !isText(node) &&
  (!isElement(node) ||
    SKIPPED.has(node.name) ||
    ["hidden", "data-no-copy", "data-nosnippet"].some((name) => attribute(node, name) !== undefined) ||
    attribute(node, "aria-hidden") === "true");
/** The children that a reader sees. Blank text between elements is not one. @param {Node} node */
const visible = (node) => (node.children ?? []).filter((child) => !dropped(child) && (!isText(child) || child.value.trim()));
/** @param {string} text */
const squash = (text) => text.replace(/\s+/g, " ");

/** @param {Node} node @param {string} name @returns {Node | undefined} */
function find(node, name) {
  for (const child of node.children ?? []) {
    if (isElement(child) && child.name === name) return child;
    const inner = find(child, name);
    if (inner) return inner;
  }
  return undefined;
}

/**
 * The text of some nodes, with a space between elements that only their styling separates.
 * @param {Node[]} nodes @param {(node: Node) => string} read
 */
function join(nodes, read) {
  let text = "";
  let afterElement = false;
  for (const node of nodes) {
    const part = dropped(node) ? "" : read(node);
    if (!part) continue;
    const apart = afterElement && isElement(node) && !/\s$/.test(text) && !/^[\s.,;:!?)\]%]/.test(part);
    text += (apart ? " " : "") + part;
    afterElement = isElement(node);
  }
  return text;
}
/** @param {Node} node @returns {string} */
const plain = (node) => (isText(node) ? decode(node.value) : join(node.children ?? [], plain));
/** @param {Node | undefined} node */
const words = (node) => (node ? squash(plain(node)).trim() : "");

/**
 * Links are absolute, and go to the Markdown copy when the page has one.
 * @param {string} href @param {Context} context
 */
function address(href, context) {
  let url;
  try {
    url = new URL(href, context.site + context.page);
  } catch {
    return undefined;
  }
  if (url.origin !== new URL(context.site).origin) return url.href;
  const page = url.pathname.replace(/\/*$/, "/");
  if (page === context.page && url.hash) return undefined;
  return context.copies.has(page) && !url.search ? context.site + copyPath(page) + url.hash : url.href;
}

/** @param {Node} node @param {Context} context @returns {string} */
function inline(node, context) {
  if (isText(node)) return squash(decode(node.value));
  if (dropped(node) || node.name === "svg") return "";
  if (node.name === "br") return "\n";
  if (node.name === "img") return attribute(node, "alt") ?? "";
  const inner = join(node.children ?? [], (child) => inline(child, context));
  const text = inner.trim();
  if (!text) return inner && " ";
  /** @param {string} open @param {string} [close] */
  const wrap = (open, close = open) => inner.replace(text, () => open + text + close);
  if (node.name === "a") {
    const href = address(attribute(node, "href") ?? "", context);
    return href ? wrap("[", `](${href})`) : inner;
  }
  if (["code", "kbd", "samp"].includes(node.name)) return text.includes("`") ? wrap("`` ", " ``") : wrap("`");
  if (["strong", "b"].includes(node.name)) return wrap("**");
  return inner;
}
/** @param {Node} node @param {Context} context */
const line = (node, context) => squash(inline(node, context)).trim();

/** The parts of a link or a list item, out of a box around them. @param {Node} node @returns {Node[]} */
const partsOf = (node) => {
  const parts = visible(node).filter((part) => isText(part) || words(part));
  return parts.length === 1 && parts[0].name === "div" ? partsOf(parts[0]) : parts;
};
/** A link that holds a name and then what describes it. @param {Node} node */
const isCard = (node) => {
  const parts = node.name === "a" ? partsOf(node) : [];
  return node.name === "a" && parts.length > 1 && parts.slice(1).every((part) => ["span", "p", "div", "h2", "h3"].includes(part.name));
};
/** @param {Node} node @returns {boolean} */
const isBlock = (node) =>
  isElement(node) &&
  !dropped(node) &&
  (BLOCKS.has(node.name) || isCard(node) || (node.name === "svg" && !!find(node, "desc")) || (node.name !== "a" && visible(node).some(isBlock)));

/** Short texts that stand apart on the page, as one sentence. @param {string[]} texts */
const sentence = (texts) =>
  texts.filter(Boolean).reduce((all, text) => (all ? `${all}${/[.:;,!?·]$/.test(all) ? "" : ","} ${text}` : text), "");

/** @param {Node} node @param {Context} context */
function card(node, context) {
  const [title, ...rest] = partsOf(node).map(words);
  return `- [${title}](${address(attribute(node, "href") ?? "", context)})${rest.length ? `: ${sentence(rest)}` : ""}`;
}

/** @param {Node} node @param {Context} context */
function table(node, context) {
  /** @type {string[][]} */
  const rows = [];
  /** @param {Node} parent */
  const visit = (parent) => {
    for (const child of visible(parent)) {
      if (child.name === "tr")
        rows.push(
          visible(child).map((cell) => {
            const parts = visible(cell);
            const text = parts.length > 1 && parts.every(isElement) ? sentence(parts.map((part) => line(part, context))) : line(cell, context);
            return text.replaceAll("|", "\\|");
          }),
        );
      else if (["thead", "tbody", "tfoot"].includes(child.name)) visit(child);
    }
  };
  visit(node);
  const caption = find(node, "caption");
  const width = Math.max(0, ...rows.map((row) => row.length));
  /** @param {string[]} row */
  const print = (row) => `| ${Array.from({ length: width }, (_, i) => row[i] ?? "").join(" | ")} |`;
  const [head, ...body] = rows;
  if (!head) return [];
  return [...(caption ? [line(caption, context)] : []), [print(head), `|${" --- |".repeat(width)}`, ...body.map(print)].join("\n")];
}

/** @param {Node} node @param {Context} context */
function list(node, context) {
  return visible(node)
    .filter((child) => child.name === "li")
    .map((item, index) => {
      const mark = node.name === "ol" ? `${index + 1}. ` : "- ";
      const parts = partsOf(item);
      // A name and its hint that only the styling keeps apart.
      if (parts.length > 1 && parts.every((part) => part.name === "span")) {
        const [name, ...rest] = parts.map((part) => line(part, context));
        return `${mark}${name}: ${sentence(rest)}`;
      }
      const own = blocks(item.children ?? [], context).map((part) => part.replace(/^#+ (.*)$/, "**$1**"));
      if (own.length === 1 && own[0].startsWith("- ")) return own[0];
      return own.length ? mark + own.join("\n").replaceAll("\n", `\n${" ".repeat(mark.length)}`) : "";
    })
    .filter(Boolean)
    .join("\n");
}

/** @param {Node} node */
function code(node) {
  const inner = find(node, "code");
  const language = attribute(node, "data-language") ?? /language-(\S+)/.exec((inner && attribute(inner, "class")) ?? "")?.[1] ?? "";
  /** @param {Node} child @returns {string} */
  const raw = (child) => (isText(child) ? decode(child.value) : (child.children ?? []).map(raw).join(""));
  const text = raw(node).replace(/^\n|\s+$/g, "");
  const fence = "`".repeat(Math.max(3, ...[...text.matchAll(/`{3,}/g)].map(([run]) => run.length + 1)));
  return `${fence}${language}\n${text}\n${fence}`;
}

/** @param {Node} node @param {Context} context @returns {string[]} */
function block(node, context) {
  if (/^h[1-6]$/.test(node.name)) {
    const text = node.name === "h1" ? words(node) : line(node, context);
    return text ? [`${"#".repeat(Number(node.name[1]))} ${text}`] : [];
  }
  if (isCard(node)) return [card(node, context)];
  switch (node.name) {
    case "hr":
      return [];
    case "pre":
      return [code(node)];
    case "figure": {
      // The bar over a sample repeats the language and holds the copy button.
      const sample = find(node, "pre");
      return sample ? [code(sample)] : blocks(node.children, context);
    }
    case "svg":
      return [`Figure: ${words(find(node, "desc"))}`];
    case "table":
      return table(node, context);
    case "ul":
    case "ol":
      return [list(node, context)].filter(Boolean);
    case "blockquote":
      return [blocks(node.children, context).join("\n\n").replace(/^/gm, "> ")];
    case "details": {
      const summary = find(node, "summary");
      return [`### ${words(summary)}`, ...blocks(node.children.filter((child) => child !== summary), context)];
    }
    case "dl": {
      /** @type {[string, string[]][]} */
      const rows = [];
      /** @param {Node} parent */
      const visit = (parent) => {
        for (const child of visible(parent)) {
          if (child.name === "dt") rows.push([words(child), []]);
          else if (child.name === "dd") rows.at(-1)?.[1].push(line(child, context));
          else visit(child);
        }
      };
      visit(node);
      return rows.length ? [rows.map(([term, values]) => `- ${term}: ${sentence(values)}`).join("\n")] : [];
    }
    default: {
      const parts = visible(node);
      // A row of links is a list, and a row of short texts is one line.
      if (node.name !== "p" && parts.length > 1 && parts.every((part) => part.name === "a" && !isCard(part)))
        return [parts.map((part) => `- ${line(part, context)}`).join("\n")];
      if (parts.length > 1 && parts.every((part) => part.name === "span")) return [sentence(parts.map((part) => line(part, context)))];
      return blocks(node.children ?? [], context);
    }
  }
}

/** The paragraphs, headings, lists and tables of some nodes. @param {Node[]} nodes @param {Context} context */
function blocks(nodes, context) {
  /** @type {string[]} */
  const out = [];
  /** @type {Node[]} */
  let run = [];
  const flush = () => {
    const text = join(run, (node) => inline(node, context))
      .replace(/ *\n */g, "\n")
      .trim();
    if (text) out.push(text);
    run = [];
  };
  for (const node of nodes) {
    if (isBlock(node)) {
      flush();
      out.push(...block(node, context));
    } else run.push(node);
  }
  flush();
  return out;
}

/** Rows of links can come as separate blocks. They are one list. @param {string[]} parts */
const text = (parts) =>
  parts.map((part, i) => (i === 0 ? "" : part.startsWith("- ") && parts[i - 1].startsWith("- ") ? "\n" : "\n\n") + part).join("");

/**
 * The copy of one built page, with its title and description.
 * @param {string} html @param {Context} context
 */
export function markdownOf(html, context) {
  const start = html.indexOf("<main");
  const end = html.lastIndexOf("</main>");
  if (start < 0 || end < start) throw new Error(`${context.page}: the page has no <main>, so it has no Markdown copy.`);
  const parts = blocks(parse(html.slice(start, end + "</main>".length)).children, context);
  const h1 = parts.findIndex((part) => part.startsWith("# "));
  if (h1 < 0) throw new Error(`${context.page}: the page has no <h1>, so its Markdown copy has no title.`);
  const [title] = parts.splice(h1, 1);
  const copy = `${text([title, context.site + context.page, ...parts])}\n`;
  const size = Buffer.byteLength(copy);
  if (size > LIMIT)
    throw new Error(`${context.page}: its Markdown copy is ${size} bytes, above ${LIMIT}. Move a long part to its own page.`);
  const description = decode(/<meta name="description" content="([^"]*)"/.exec(html)?.[1] ?? "");
  return { title: title.slice(2), description, copy };
}

/** @param {string} root @param {string} [folder] @returns {Promise<string[]>} the paths of the built pages */
async function pagesOf(root, folder = "") {
  const entries = await readdir(path.join(root, folder), { withFileTypes: true });
  const nested = await Promise.all(
    entries.map((entry) => {
      if (entry.isDirectory()) return pagesOf(root, `${folder}${entry.name}/`);
      return entry.name === "index.html" ? [`/${folder}`] : [];
    }),
  );
  return nested.flat().sort();
}

/** Writes the copies and `pages.json`, the list that the 404 answer searches. @param {string} root @param {string} site */
export async function writeCopies(root, site) {
  const copies = new Set((await pagesOf(root)).filter(isPublicPage));
  const pages = await Promise.all(
    [...copies].map(async (page) => {
      const html = await readFile(path.join(root, page, "index.html"), "utf8");
      const { title, description, copy } = markdownOf(html, { site, page, copies });
      await writeFile(path.join(root, copyPath(page)), copy);
      return { path: page, title, description };
    }),
  );
  await writeFile(path.join(root, "pages.json"), JSON.stringify(pages));
  return pages;
}

/** @returns {import("astro").AstroIntegration} */
export default function markdownPages() {
  let site = "";
  return {
    name: "micaforge:markdown-pages",
    hooks: {
      "astro:config:done": ({ config }) => {
        site = new URL(config.site ?? "https://micaforge.com").origin;
      },
      "astro:build:done": async ({ dir, logger }) => {
        const pages = await writeCopies(fileURLToPath(dir), site);
        logger.info(`${pages.length} Markdown copies`);
      },
    },
  };
}
