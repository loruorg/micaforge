/**
 * Copies: one `copy` event each time someone copies from the page, so a docs
 * site learns which code blocks and which sections people take with them.
 *
 * Turned on with `data-copy` on the script tag. Text leaves a page two ways,
 * and both are seen:
 *
 * - **A selection**, copied with the keyboard or the context menu, or by a
 *   copy button that calls `document.execCommand("copy")`. The browser fires
 *   `copy`.
 * - **A copy button that writes through the Clipboard API**
 *   (`navigator.clipboard.writeText` or `write`). That fires no event, so the
 *   plugin wraps the two calls. The wrapper reports and then calls the
 *   original with the same arguments, so the copy itself is never changed.
 *
 * What is sent is never the copied text, and no field value is read. A copy
 * button's text is compared with the code blocks near the button, on the page,
 * to find the one it copied. `event_name` is `code` when the copy
 * came from a code block (a `pre` or `code`, or a button beside one) and `text`
 * otherwise. The properties are `section`, the text of the nearest heading
 * above the block (page content, cut to {@link MAX_SECTION} characters),
 * `lang`, the code block's language when its markup names one, and `chars`,
 * the length of what was copied. A page view sends at most
 * {@link MAX_PER_PAGE} copies.
 */
import { cut, guard, plugin } from "./plugin.js";

/** Copies per page view, at most. */
export const MAX_PER_PAGE = 30;
/** Characters of a section heading kept. */
export const MAX_SECTION = 80;
/** How long a click names the element a Clipboard API write came from. */
export const CLICK_MS = 1500;

const HEADINGS = "h1,h2,h3,h4,h5,h6";
const LANG = /\b(?:language|lang)-([\w#+.-]{1,20})/;

/** The element `node` is, or the element it is in. */
const elementOf = (node: any): any => (node && node.nodeType == 1 ? node : node && node.parentElement);

/** Whitespace folded, for comparing a copy with a block. */
const fold = (s: string): string => s.replace(/\s+/g, " ").trim();

/**
 * The code block a copy came from: the `pre` (or lone `code`) that holds `el`,
 * or, for a copy button, the block near the button whose text holds the
 * copied `text`. A selection outside code passes no `text` and gets `null`,
 * as does a button whose copy matches no block nearby.
 */
export function codeBlockOf(el: any, text?: string): any {
  const own = el.closest("pre,code");
  if (own) return own.closest("pre") || own;
  const want = fold(text || "");
  if (!want) return null;
  for (let e = el.parentElement, depth = 0; e && depth < 5; e = e.parentElement, depth++)
    for (const b of e.querySelectorAll("pre,code"))
      if (fold(b.textContent || "").includes(want)) return b.closest("pre") || b;
  return null;
}

/** The language a code block's markup names, or `""`. */
export function langOf(block: any): string {
  for (const e of [block, block.querySelector("code"), block.parentElement]) {
    if (!e) continue;
    const named = e.getAttribute("data-language") || e.getAttribute("data-lang");
    if (named) return cut(named, 20).toLowerCase();
    const m = LANG.exec(e.className || "");
    if (m) return m[1].toLowerCase();
  }
  return "";
}

/**
 * The text of the last heading before `el` in the document, without the `#`
 * or `¶` an anchor link adds, or `""` above the first heading.
 */
export function sectionOf(el: any, doc: any): string {
  let last: any = null;
  for (const h of doc.querySelectorAll(HEADINGS)) {
    // A heading that holds `el`, or comes before it.
    if (h == el || h.contains(el) || h.compareDocumentPosition(el) & 4) last = h;
    else break;
  }
  return last
    ? cut(
        last.textContent
          .replace(/\s+/g, " ")
          .replace(/[\s#¶§]+$/, "")
          .trim(),
        MAX_SECTION,
      )
    : "";
}

/**
 * The event for a copy from `el` of `chars` characters. `text`, for a copy
 * button, is what it copied: it is compared with the blocks near the button
 * and never sent.
 */
export function copyEvent(
  el: any,
  chars: number,
  doc: any,
  text?: string,
): { name: string; props: Record<string, string | number> } {
  const block = codeBlockOf(el, text),
    props: Record<string, string | number> = { section: sectionOf(block || el, doc) };
  if (block) {
    const lang = langOf(block);
    if (lang) props.lang = lang;
  }
  if (chars > 0) props.chars = chars;
  return { name: block ? "code" : "text", props: props };
}

plugin("copy", (t, w) => {
  const D = w.document,
    clip = w.navigator && w.navigator.clipboard;
  let page = "",
    sent = 0,
    clicked: any = null,
    clickedAt = 0;

  const report = (el: any, chars: number, text?: string) => {
    const here = w.location.pathname;
    if (here != page) {
      page = here;
      sent = 0;
    }
    if (!el || sent >= MAX_PER_PAGE) return;
    sent++;
    const e = copyEvent(el, chars, D, text);
    t.x("copy", { name: e.name, props: e.props, raw: true });
  };

  /** The element a button-driven copy came from: the last click, when recent. */
  const source = (fallback: any) => (Date.now() - clickedAt < CLICK_MS && clicked) || fallback;

  D.addEventListener(
    "click",
    guard((ev: any) => {
      clicked = elementOf(ev.target);
      clickedAt = Date.now();
    }),
    true,
  );

  D.addEventListener(
    "copy",
    guard((ev: any) => {
      const target = elementOf(ev.target);
      // A field: a copy button's hidden helper, or a field someone copied
      // from. A field's value is never read, so only its length is known, and
      // the click (a button's) names the place.
      if (target && /^(INPUT|TEXTAREA)$/.test(target.tagName))
        return report(source(target), (target.selectionEnd || 0) - (target.selectionStart || 0));
      const sel = w.getSelection && w.getSelection();
      if (!sel || sel.isCollapsed) return;
      report(elementOf(sel.anchorNode), ("" + sel).length);
    }),
    true,
  );

  if (clip)
    for (const k of ["writeText", "write"]) {
      const orig = clip[k];
      if (typeof orig != "function") continue;
      clip[k] = function (data: any) {
        guard(() => {
          const text = typeof data == "string" ? data : "";
          report(source(D.activeElement || D.body), text.length, text);
        })();
        return orig.apply(clip, arguments as any);
      };
    }
});
