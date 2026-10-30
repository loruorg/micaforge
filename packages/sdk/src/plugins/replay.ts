/**
 * Session replay: a recording of the page in the rrweb-compatible event format
 * the dashboard's player draws (`docs/CONTRACT.md` §1.5), sent in batches to
 * `POST /api/track/replay`.
 *
 * Loaded with `data-replay` on the script tag. Before it records anything it
 * asks `GET /api/track/replay` whether this visit is recorded: the site's
 * owner turns replay on per site, sets the share of visitors recorded (drawn
 * on the server, per visitor and day) and can mask every text. A site with
 * replay off costs the page that one small request and nothing else, and the
 * server refuses frames for it anyway.
 *
 * What is never recorded, decided here before a frame exists:
 *
 * - **A field's value.** A text field or a textarea is recorded as `*`, one per
 *   character, and its input frames carry the same placeholder with
 *   `masked: true`. A password or hidden field has no value at all. A
 *   checkbox, a radio button, a select and a file field have no state: which
 *   one was chosen is a value too.
 * - **Script and noscript content.** Each is recorded as an empty comment, so
 *   nothing of it is kept and the page's structure still lines up.
 * - **A blocked element** (`data-mf-block` or class `mf-block`, and every
 *   iframe, frame, object and embed): a box of the same size with nothing in
 *   it, drawn by the player as blocked.
 * - **Masked text** (`data-mf-mask`, anything editable, a textarea, or every
 *   text on the page with `data-replay-mask-text` or the site's setting): each
 *   character but white space becomes `*`, and so do the text attributes
 *   (`title`, `alt`, `placeholder`, the `aria-*` labels).
 * - Inline event handlers and `javascript:` URLs.
 *
 * The page address in a frame is the one the tracker reports, so `data-mask`
 * and `data-strip-query` apply to it; links inside the page are recorded as
 * they are written. Stylesheets the page can read are inlined (`_cssText`),
 * with their `url()`s made absolute, so the player needs nothing from the
 * site to draw it; one it cannot read keeps its absolute `href`.
 *
 * Everything sent passes the core's gates: each batch is built through the
 * core's `x` and sent only when the core would send a hit from this page now
 * (opt-out, sample, `data-exclude`). A page the core stops reporting pauses
 * the recording, and the next one it reports starts again with a new
 * snapshot. Every limit below is per page view, and reaching one stops the
 * recording, because a recording with a hole in it does not play.
 */
import type { Payload, TrackerApi } from "../types.js";
import { guard, plugin } from "./plugin.js";

/** Frames per page view, at most. */
export const MAX_FRAMES = 20_000;
/** Bytes of frames per page view, at most. */
export const MAX_BYTES = 8 * 1024 * 1024;
/** One frame, at most. The server keeps nothing larger. */
export const MAX_FRAME_BYTES = 2 * 1024 * 1024;
/** Longest recording of one page view. */
export const MAX_MS = 60 * 60_000;
/**
 * No input for this long ends the recording. It is the session window: a
 * visitor idle this long has started a new session, which this recording's
 * snapshot does not belong to.
 */
export const IDLE_MS = 30 * 60_000;
/** A batch goes out at least this often while there is something in it. */
export const FLUSH_MS = 5000;
/** A batch goes out early at this size, so it still fits in a beacon. */
export const BEACON_BYTES = 48 * 1024;
/** Frames per batch, at most. */
export const BATCH_FRAMES = 500;
/** Pointer positions are read at most this often... */
export const MOVE_MS = 50;
/** ...and sent as one frame per this many milliseconds. */
export const MOVE_FRAME_MS = 500;
/** A scrolling box is read at most this often. */
export const SCROLL_MS = 100;
/** A resizing window is read at most this often. */
export const RESIZE_MS = 250;
/** DOM changes are collected for this long and written as one frame. */
export const MUTATION_MS = 50;

/** An element recorded as a box of its size, with nothing inside. */
export const BLOCK = "[data-mf-block],.mf-block";
/** An element whose text is masked. Anything a person types into is too. */
export const MASK = '[data-mf-mask],[contenteditable]:not([contenteditable="false"]),textarea';

/** Embedded documents and plugins: always a blocked box. */
const EMBED = /^(iframe|frame|object|embed)$/;
/** Recorded as an empty comment. */
const DROP = /^(script|noscript)$/;
const URL_ATTR = /^(href|src|poster|action|formaction|xlink:href|background)$/;
const TEXT_ATTR =
  /^(title|alt|placeholder|label|content|aria-(label|description|placeholder|valuetext|roledescription))$/;
/** Inputs whose value is a label on the page rather than something typed. */
const BUTTON = /^(submit|button|reset|image)$/;
/** Inputs that carry no typed text, or carry a choice: no value, no input frames. */
const NO_TEXT = /^(password|hidden|checkbox|radio|file|range|color)$/;
const SVG = "http://www.w3.org/2000/svg";
const CLICKS: Record<string, number> = { click: 2, contextmenu: 3, dblclick: 4 };

/** Each character but white space, as `*`: the shape of the text and nothing else. */
export const maskText = (s: string): string => s.replace(/\S/g, "*");

/** `u` made absolute against `base`. Fragments, `data:` and full URLs are left as they are. */
export const absUrl = (u: string, base: string): string => {
  try {
    return /^(#|data:|[a-z][\w+.-]*:)/i.test(u.trim()) ? u : new URL(u, base).href;
  } catch {
    return u;
  }
};

/** Every candidate in a `srcset`, made absolute. */
export const absSrcset = (v: string, base: string): string =>
  v.replace(/(^|,)(\s*)(\S+)/g, (_, sep, space, u) => sep + space + absUrl(u, base));

/** Every `url()` in a stylesheet or a `style` attribute, made absolute. */
export const absCss = (css: string, base: string): string =>
  css.replace(
    /url\(\s*(['"]?)(.*?)\1\s*\)/g,
    (m, q, u) => (u ? "url(" + q + absUrl(u, base) + q + ")" : m),
  );

plugin("replay", (t: TrackerApi, w: any) => {
  const D = w.document,
    N = w.navigator,
    own = D.currentScript,
    src: string = (own && own.src) || "",
    cut = src.lastIndexOf("/p/replay.js"),
    tag = D.querySelector("script[data-site]"),
    forced = tag && tag.getAttribute("data-replay-mask-text");
  // Loaded by the core, from `<endpoint>/p/replay.js`: the endpoint is where it came from.
  if (cut < 0) return;
  const endpoint = src.slice(0, cut) + "/replay";

  /** The hit the core would send from this page now, or nothing when it would send none. */
  const header = (): Payload | undefined => {
    let h: Payload | undefined;
    t.x("custom", { raw: true, f: (p: Payload) => (h = p) });
    return h;
  };

  const first = header();
  if (!first) return;
  w.fetch(endpoint + "?s=" + first.s + "&u=" + encodeURIComponent(first.u) + (first.a ? "&a=" + first.a : ""))
    .then((r: any) => r.json())
    .then(
      guard((b: any) => {
        const d = b && b.data;
        if (d && d.record)
          record(!!d.mask_text || (forced != null && !/^(false|0|off|no)$/i.test(forced)));
      }),
      () => {},
    );

  const record = (maskAll: boolean) => {
    const ids = new WeakMap<any, number>(),
      // Sheets the page has written through the CSSOM: their text is in their
      // rules, not in the element.
      touched = new WeakSet<any>(),
      restyled = new Set<any>(),
      lastLen = new Map<number, number>(),
      waiting = new Set<any>(),
      began = Date.now();
    let next = 1,
      buf: string[] = [],
      bufBytes = 0,
      seq = 0,
      frames = 0,
      bytes = 0,
      active = began,
      paused = false,
      stopped = false,
      snapped = false,
      href = "",
      pending: any[] = [],
      mutTimer: any = 0,
      flushTimer: any = 0,
      moveTimer: any = 0,
      moves: { x: number; y: number; id: number; t: number }[] = [],
      lastMove = 0,
      scrolled: any[] = [];

    const observer = new w.MutationObserver(
      guard((records: any[]) => {
        for (const r of records) pending.push(r);
        if (!mutTimer) mutTimer = w.setTimeout(guard(drain), MUTATION_MS);
      }),
    );

    // Bytes as sent. Short ASCII, the shape of most frames, is its length.
    const size = (s: string): number =>
      s.length < 2048 && !/[^\x00-\x7f]/.test(s) ? s.length : new w.Blob([s]).size;
    const tagOf = (el: any): string => ((el && el.tagName) || "").toLowerCase();
    const idOf = (n: any): number => {
      let id = ids.get(n);
      if (!id) ids.set(n, (id = next++));
      return id;
    };
    /** The id of `n` or of the nearest recorded box around it. */
    const idUp = (n: any): number => {
      for (; n; n = n.parentNode) if (ids.get(n)) return ids.get(n) as number;
      return 0;
    };
    const masks = (el: any): boolean => maskAll || !!(el && el.closest && el.closest(MASK));
    const blocked = (el: any): boolean => EMBED.test(tagOf(el)) || el.matches(BLOCK);
    const textField = (el: any): boolean =>
      tagOf(el) == "textarea" || (tagOf(el) == "input" && !NO_TEXT.test(el.type) && !BUTTON.test(el.type));

    /* serialising */

    const cssOf = (el: any, link: boolean): string | undefined => {
      const sheet = el.sheet;
      let css: string | undefined;
      try {
        if (sheet && (link || touched.has(sheet) || !el.textContent.trim()))
          css = Array.from(sheet.cssRules, (r: any) => r.cssText).join("");
      } catch {}
      if (!link && css == null) css = el.textContent;
      return css ? absCss(css, (sheet && sheet.href) || el.href || D.baseURI) : link ? undefined : "";
    };

    /** One attribute as it is recorded, or `null` for one that is not. */
    const attr = (el: any, tag: string, k: string, v: string, mask: boolean): string | null => {
      k = k.toLowerCase();
      const button = tag == "input" && BUTTON.test(el.type);
      // A field's value and state are what a person typed or chose; the
      // snapshot writes the masked value itself, from the field.
      if (/^on|^(checked|selected)$/.test(k) || (k == "value" && !button && /^(input|textarea)$/.test(tag)))
        return null;
      if (URL_ATTR.test(k)) return /^\s*javascript:/i.test(v) ? null : absUrl(v, D.baseURI);
      if (k == "srcset") return absSrcset(v, D.baseURI);
      if (k == "style") return absCss(v, D.baseURI);
      return mask && (TEXT_ATTR.test(k) || k == "value") ? maskText(v) : v;
    };

    const kids = (n: any, mask: boolean): any[] => {
      const out: any[] = [];
      for (let c = n.firstChild; c; c = c.nextSibling) {
        const s = serialize(c, mask);
        if (s) out.push(s);
      }
      return out;
    };

    const element = (el: any, mask: boolean): any => {
      const tag = tagOf(el),
        id = idOf(el),
        svg = el.namespaceURI == SVG,
        attributes: any = {};
      if (DROP.test(tag)) return { type: 5, textContent: "", id: id };
      if (!snapped && (el.scrollTop || el.scrollLeft) && scrolled.length < 200) scrolled.push(el);
      if (blocked(el)) {
        const r = el.getBoundingClientRect();
        let style = el.getAttribute("style") || "";
        // A box needs a block to have a size.
        if (w.getComputedStyle(el).display == "inline") style += ";display:inline-block";
        if (el.getAttribute("class")) attributes.class = el.getAttribute("class");
        if (style) attributes.style = absCss(style, D.baseURI);
        attributes.rr_width = Math.round(r.width) + "px";
        attributes.rr_height = Math.round(r.height) + "px";
        return {
          type: 2,
          tagName: EMBED.test(tag) ? "div" : svg ? el.tagName : tag,
          attributes: attributes,
          childNodes: [],
          needBlock: true,
          id: id,
        };
      }
      mask = mask || el.matches(MASK);
      for (const a of el.attributes) {
        const v = attr(el, tag, a.name, a.value, mask);
        if (v != null) attributes[a.name] = v;
      }
      if (tag == "input" && textField(el) && el.value)
        attributes.value = "*".repeat(Math.min(el.value.length, 1000));
      const css =
        tag == "style" || (tag == "link" && /stylesheet/i.test(el.rel)) ? cssOf(el, tag == "link") : undefined;
      if (css != null) attributes._cssText = css;
      const node: any = { type: 2, tagName: svg ? el.tagName : tag, attributes: attributes, childNodes: [], id: id };
      if (svg) node.isSVG = true;
      // A stylesheet's text is its `_cssText`; its children would say it twice.
      if (css == null) node.childNodes = kids(el, mask);
      return node;
    };

    const serialize = (n: any, mask: boolean): any => {
      const type = n.nodeType;
      if (type == 1) return element(n, mask);
      if (type == 3) return { type: 3, textContent: mask ? maskText(n.textContent) : n.textContent, id: idOf(n) };
      if (type == 9) return { type: 0, childNodes: kids(n, mask), id: idOf(n) };
      if (type == 10)
        return { type: 1, name: n.name, publicId: n.publicId, systemId: n.systemId, id: idOf(n) };
      // A comment keeps its place and nothing of what it said.
      if (type == 8 || type == 4) return { type: 5, textContent: "", id: idOf(n) };
      return null;
    };

    /* frames and batches */

    const add = (type: number, data: any, at = Date.now()): void => {
      if (stopped || paused) return;
      if (at - began > MAX_MS || at - active > IDLE_MS) return stop();
      const s = JSON.stringify({ type: type, data: data, timestamp: at }),
        n = size(s);
      if (n > MAX_FRAME_BYTES || frames >= MAX_FRAMES || bytes + n > MAX_BYTES) return stop();
      if (bufBytes + n > MAX_FRAME_BYTES || buf.length >= BATCH_FRAMES) send();
      buf.push(s);
      bufBytes += n;
      bytes += n;
      frames++;
      if (bufBytes >= BEACON_BYTES) send();
      else if (!flushTimer) flushTimer = w.setTimeout(guard(flush), FLUSH_MS);
    };

    /** The core's transport rules: a beacon first, then `fetch`, kept alive when it fits. */
    const send = () => {
      w.clearTimeout(flushTimer);
      flushTimer = 0;
      if (!buf.length) return;
      const h = header(),
        f = buf,
        n = bufBytes,
        q = seq;
      buf = [];
      bufBytes = 0;
      seq += f.length;
      // The core would send nothing from this page now: what it recorded is
      // dropped, and the recording waits for a page the core reports.
      if (!h) return void (paused = true);
      const body =
        '{"s":' + h.s + ',"u":' + JSON.stringify(h.u) + ',"v":' + JSON.stringify(h.v) +
        (h.a ? ',"a":' + h.a : "") + ',"q":' + q + ',"f":[' + f.join(",") + "]}";
      try {
        if (N.sendBeacon(endpoint, body)) return;
      } catch {}
      w.fetch(endpoint, { method: "POST", body: body, keepalive: n < 60000 }).catch(() => {});
    };

    const flush = () => {
      drain();
      moved();
      send();
    };

    const stop = () => {
      if (stopped) return;
      stopped = true;
      observer.disconnect();
      // A recording whose snapshot never went into the buffer has nothing to play.
      if (snapped) send();
      buf = [];
    };

    const meta = (h: Payload) => {
      href = h.u;
      add(4, { href: h.u, width: w.innerWidth, height: w.innerHeight });
    };

    const snapshot = (h: Payload) => {
      pending = [];
      observer.takeRecords();
      restyled.clear();
      scrolled = [];
      snapped = false;
      const node = serialize(D, maskAll);
      meta(h);
      add(2, { node: node, initialOffset: { left: w.scrollX || 0, top: w.scrollY || 0 } });
      if (stopped) return;
      snapped = true;
      // The player can only scroll a box that is already in its page, so the
      // boxes that were scrolled follow the snapshot.
      for (const el of scrolled) add(3, { source: 3, id: ids.get(el), x: el.scrollLeft, y: el.scrollTop });
    };

    /* what changed */

    /** Write the DOM changes collected so far as one mutation frame. */
    const drain = () => {
      w.clearTimeout(mutTimer);
      mutTimer = 0;
      const records = pending.concat(observer.takeRecords());
      pending = [];
      // While paused the changes are not frames, and the snapshot that ends
      // the pause supersedes them.
      if (paused || stopped || (!records.length && !restyled.size)) return restyled.clear();
      const removes: any[] = [],
        adds: any[] = [],
        texts: any[] = [],
        attributes: any[] = [],
        added = new Set<any>(),
        textAt = new Set<any>(),
        attrAt = new Map<any, Record<string, 1>>();

      for (const r of records) {
        const target = r.target,
          id = ids.get(target),
          el = target.nodeType == 1 ? target : target.parentNode;
        if (!id || !el || (el.closest && el.closest(BLOCK))) continue;
        if (tagOf(el) == "style") restyled.add(el);
        else if (DROP.test(tagOf(el)) || (el == target && blocked(el))) continue;
        else if (r.type == "childList") {
          for (const n of r.removedNodes) if (ids.get(n)) removes.push({ parentId: id, id: ids.get(n) });
          for (const n of r.addedNodes) added.add(n);
        } else if (r.type == "characterData") textAt.add(target);
        else (attrAt.get(target) || attrAt.set(target, {}).get(target)!)[r.attributeName] = 1;
      }

      // Only the outermost added node is written; it carries its subtree.
      const outer = (n: any) => {
        for (let p = n.parentNode; p; p = p.parentNode) if (added.has(p)) return false;
        return D.contains(n);
      };
      const roots = [...added].filter(outer).sort((a, b) => (a.compareDocumentPosition(b) & 4 ? -1 : 1));
      for (const n of roots) {
        const p = n.parentNode,
          pid = ids.get(p);
        if (!pid) continue;
        if (tagOf(p) == "style") {
          restyled.add(p);
          continue;
        }
        if (p.nodeType == 1 && (DROP.test(tagOf(p)) || blocked(p))) continue;
        const node = serialize(n, masks(p.nodeType == 1 ? p : null));
        if (!node) continue;
        // The next sibling the player already has: one added in this same
        // frame may not exist there yet when this one is placed.
        let s = n.nextSibling;
        while (s && (added.has(s) || !ids.get(s))) s = s.nextSibling;
        adds.push({ parentId: pid, nextId: s ? ids.get(s) : null, node: node });
      }

      textAt.forEach((n) => {
        if (D.contains(n))
          texts.push({
            id: ids.get(n),
            value: masks(n.parentNode) ? maskText(n.textContent) : n.textContent,
          });
      });
      attrAt.forEach((names, el) => {
        if (!D.contains(el)) return;
        const tag = tagOf(el),
          mask = masks(el),
          out: any = {};
        let any = 0;
        for (const k in names) {
          const raw = el.getAttribute(k),
            v = raw == null ? null : attr(el, tag, k, raw, mask);
          if (v == null && raw != null) continue;
          out[k] = v;
          any = 1;
        }
        if (any) attributes.push({ id: ids.get(el), attributes: out });
      });
      restyled.forEach((el) => {
        if (ids.get(el) && D.contains(el))
          attributes.push({ id: ids.get(el), attributes: { _cssText: cssOf(el, false) } });
      });
      restyled.clear();

      if (removes.length || adds.length || texts.length || attributes.length)
        add(3, { source: 0, texts: texts, attributes: attributes, removes: removes, adds: adds });
    };

    /** The pointer positions collected so far, as one frame. */
    const moved = () => {
      w.clearTimeout(moveTimer);
      moveTimer = 0;
      if (!moves.length) return;
      const at = Date.now();
      // Offsets back from the frame's own time, as rrweb writes them.
      const positions = moves.map((m) => ({ x: m.x, y: m.y, id: m.id, timeOffset: m.t - at }));
      add(3, { source: 1, positions: positions }, at);
      moves = [];
    };

    /** Somebody did something. Past the idle limit, the recording has already ended. */
    const touch = () => {
      const now = Date.now();
      if (now - active > IDLE_MS) stop();
      active = now;
    };

    const on = (target: any, type: string, fn: (ev: any) => void, opts: any = true) =>
      target.addEventListener(type, guard(fn), opts);

    /** One reading per `ms` for `key`, taken at the end of the wait. */
    const later = (key: any, ms: number, fn: () => void) => {
      if (waiting.has(key)) return;
      waiting.add(key);
      w.setTimeout(
        guard(() => {
          waiting.delete(key);
          drain();
          fn();
        }),
        ms,
      );
    };

    /** The page address changed: a new page view for the gates, and for the player. */
    const nav = guard(() => {
      const h = header();
      if (!h) paused = true;
      else if (paused) {
        paused = false;
        snapshot(h);
      } else if (h.u != href) meta(h);
    });

    /* start */

    const h = header();
    if (!h) return;
    snapshot(h);
    if (stopped) return;
    // Watched from the snapshot on: nothing can change the page between the
    // two, and a snapshot that failed leaves nothing behind it running.
    observer.observe(D, { subtree: true, childList: true, attributes: true, characterData: true });

    const proto = w.CSSStyleSheet && w.CSSStyleSheet.prototype;
    const restyle = guard((sheet: any) => {
      touched.add(sheet);
      const n = sheet.ownerNode;
      if (stopped || tagOf(n) != "style" || !ids.get(n)) return;
      restyled.add(n);
      if (!mutTimer) mutTimer = w.setTimeout(guard(drain), MUTATION_MS);
    });
    // A rule added through the CSSOM changes no element, so no mutation says
    // so. Both methods are wrapped to note the sheet, and otherwise left
    // exactly as they were: same arguments, same result, same exceptions.
    for (const k of ["insertRule", "deleteRule"]) {
      const orig = proto && proto[k];
      if (typeof orig == "function")
        proto[k] = function (this: unknown, ...a: unknown[]) {
          const r = orig.apply(this, a);
          restyle(this);
          return r;
        };
    }

    const point = (ev: any) => {
      touch();
      const now = Date.now(),
        p = ev.touches ? ev.touches[0] : ev;
      if (now - lastMove < MOVE_MS || !p) return;
      lastMove = now;
      drain();
      moves.push({ x: Math.round(p.clientX), y: Math.round(p.clientY), id: idUp(ev.target), t: now });
      if (!moveTimer) moveTimer = w.setTimeout(guard(moved), MOVE_FRAME_MS);
    };
    on(D, "mousemove", point, { capture: true, passive: true });
    on(D, "touchmove", point, { capture: true, passive: true });
    on(D, "keydown", touch);

    for (const k in CLICKS)
      on(D, k, (ev) => {
        touch();
        drain();
        let x = ev.clientX,
          y = ev.clientY;
        // A key pressed on a button is a click with no position: it happened
        // on the button, so it is drawn there.
        if (!ev.detail && !x && !y && ev.target.getBoundingClientRect) {
          const r = ev.target.getBoundingClientRect();
          x = r.left + r.width / 2;
          y = r.top + r.height / 2;
        }
        add(3, { source: 2, type: CLICKS[k], id: idUp(ev.target), x: Math.round(x), y: Math.round(y) });
      });

    on(
      D,
      "scroll",
      (ev) => {
        touch();
        const el = ev.target,
          page = el == D || el == D.documentElement || el == D.scrollingElement;
        if (!ids.get(el)) return;
        later(el, SCROLL_MS, () =>
          add(3, {
            source: 3,
            id: ids.get(el),
            x: Math.round(page ? w.scrollX : el.scrollLeft),
            y: Math.round(page ? w.scrollY : el.scrollTop),
          }),
        );
      },
      { capture: true, passive: true },
    );

    on(w, "resize", () =>
      later(w, RESIZE_MS, () => add(3, { source: 4, width: w.innerWidth, height: w.innerHeight })),
    );

    const typed = (ev: any) => {
      touch();
      drain();
      const el = ev.target,
        id = ids.get(el);
      if (!id || !textField(el) || el.closest(BLOCK)) return;
      const n = Math.min(("" + el.value).length, 1000);
      if (lastLen.get(id) === n) return;
      lastLen.set(id, n);
      add(3, { source: 5, id: id, text: "*".repeat(n), masked: true });
    };
    on(D, "input", typed);
    on(D, "change", typed);

    // Pages that change their address in place. The frames of the page being
    // left go out under its own address before it changes.
    for (const k of ["pushState", "replaceState"]) {
      const orig = w.history && w.history[k];
      if (typeof orig == "function")
        w.history[k] = function (this: unknown, ...a: unknown[]) {
          const before = w.location.href;
          try {
            if (a[2] != null && new URL("" + a[2], before).href != before) flush();
          } catch {}
          const r = orig.apply(this, a);
          if (w.location.href != before) nav();
          return r;
        };
    }
    on(w, "popstate", nav);
    on(w, "hashchange", nav);
    on(w, "pagehide", flush);
    on(D, "visibilitychange", () => D.visibilityState == "hidden" && flush());
  };
});
