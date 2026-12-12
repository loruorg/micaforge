/**
 * The homepage's motion: the hero's readers reaching the page and the counts
 * ticking, the preview's chart drawing in, its figures counting up, its live
 * feed ticking, and the feature visuals building when they scroll into view.
 *
 * Everything is complete in the markup first. Nothing here runs under reduced
 * motion, and an element is only held in its starting pose (`data-armed`) when
 * this script is about to release it.
 */

type LiveEvent = { kind: "people" | "ai-referral" | "crawler"; who: string; page: string };

const FEED_MS = 2600;
const COUNT_MS = 900;
/** Figures tick up the last stretch to their value, never from zero: the number is readable at once. */
const COUNT_FROM = 0.86;

const nf = new Intl.NumberFormat("en-US");

function onceVisible(el: Element, threshold: number, run: () => void) {
  const io = new IntersectionObserver(
    (entries) => {
      if (entries.some((e) => e.isIntersecting)) {
        io.disconnect();
        run();
      }
    },
    { threshold },
  );
  io.observe(el);
}

function countUp(el: HTMLElement) {
  const target = Number(el.dataset.count);
  if (!Number.isFinite(target)) return;
  const started = performance.now();
  const tick = (now: number) => {
    const t = Math.min(1, (now - started) / COUNT_MS);
    const eased = 1 - Math.pow(2, -10 * t);
    const share = t === 1 ? 1 : COUNT_FROM + (1 - COUNT_FROM) * eased;
    el.textContent = nf.format(Math.round(target * share));
    if (t < 1) requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

function eventNode(e: LiveEvent): HTMLLIElement {
  const li = document.createElement("li");
  li.className = "hp__event is-new";
  li.dataset.kind = e.kind;
  const mark = document.createElement("span");
  mark.className = "hp__event-mark";
  mark.setAttribute("aria-hidden", "true");
  const text = document.createElement("span");
  text.className = "hp__event-text";
  const who = document.createElement("strong");
  who.textContent = e.who;
  const verb = document.createElement("span");
  verb.textContent = e.kind === "crawler" ? "crawled" : e.who === "Direct" ? "visit to" : "sent a visitor to";
  text.append(who, verb);
  const page = document.createElement("span");
  page.className = "hp__event-page";
  page.textContent = e.page;
  li.append(mark, text, page);
  return li;
}

/**
 * Runs `step` on a jittered timer while `el` is on screen and the tab is
 * shown, and stops otherwise, so nothing ticks where no one can see it.
 */
function whileVisible(el: Element, every: () => number, step: () => void) {
  let visible = false;
  let timer = 0;
  const schedule = () => {
    timer = window.setTimeout(() => {
      timer = 0;
      step();
      sync();
    }, every());
  };
  const sync = () => {
    const run = visible && document.visibilityState === "visible";
    if (run && !timer) schedule();
    if (!run && timer) {
      window.clearTimeout(timer);
      timer = 0;
    }
  };
  new IntersectionObserver((entries) => {
    visible = entries.some((e) => e.isIntersecting);
    sync();
  }).observe(el);
  document.addEventListener("visibilitychange", sync);
}

const EASE_IN_OUT = "cubic-bezier(0.77, 0, 0.175, 1)";

/**
 * The hero. Each tick, one reader sends a mark to the page: an AI crawler
 * often, a person sent by an AI answer now and then. When a mark lands, its
 * count goes up and the ratio between the two counts, the Citation Gap, is
 * worked out again.
 */
function startIdea(root: HTMLElement) {
  const stage = root.querySelector<HTMLElement>(".idea__stage");
  const page = root.querySelector<HTMLElement>(".idea__page");
  const ai = Array.from(root.querySelectorAll<HTMLElement>('[data-reader="ai"]'));
  const people = Array.from(root.querySelectorAll<HTMLElement>('[data-reader="people"]'));
  const reads = root.querySelector<HTMLElement>('[data-idea-count="reads"]');
  const back = root.querySelector<HTMLElement>('[data-idea-count="back"]');
  const gap = root.querySelector<HTMLElement>('[data-idea-count="gap"]');
  if (!stage || !page || !ai.length || !people.length || !reads || !back || !gap) return;

  let nReads = Number(reads.textContent?.replace(/,/g, "")) || 0;
  let nBack = Number(back.textContent?.replace(/,/g, "")) || 1;
  let aiAt = 0;
  let peopleAt = 0;
  let tick = 0;

  const bump = (el: HTMLElement) => {
    el.classList.add("is-bumped");
    window.setTimeout(() => el.classList.remove("is-bumped"), 420);
  };

  /** Where the mark leaves the reader's label and where it meets the page. */
  const path = (from: HTMLElement) => {
    const s = stage.getBoundingClientRect();
    const f = from.getBoundingClientRect();
    const p = page.getBoundingClientRect();
    const fy = f.top + f.height / 2 - s.top;
    const fx = f.left + f.width / 2 - s.left;
    const jitter = (span: number) => (Math.random() - 0.5) * span;
    if (f.right <= p.left) return { x0: f.right - s.left + 6, y0: fy, x1: p.left - s.left + 2, y1: p.top - s.top + p.height / 2 + jitter(p.height * 0.6) };
    if (f.left >= p.right) return { x0: f.left - s.left - 6, y0: fy, x1: p.right - s.left - 2, y1: p.top - s.top + p.height / 2 + jitter(p.height * 0.6) };
    if (f.bottom <= p.top) return { x0: fx, y0: f.bottom - s.top + 4, x1: p.left - s.left + p.width / 2 + jitter(p.width * 0.7), y1: p.top - s.top + 2 };
    return { x0: fx, y0: f.top - s.top - 4, x1: p.left - s.left + p.width / 2 + jitter(p.width * 0.7), y1: p.bottom - s.top - 2 };
  };

  const send = (from: HTMLElement, kind: "ai" | "people", land: () => void) => {
    from.classList.add("is-on");
    window.setTimeout(() => from.classList.remove("is-on"), 700);
    const { x0, y0, x1, y1 } = path(from);
    const dot = document.createElement("span");
    dot.className = "idea__dot";
    dot.dataset.kind = kind;
    dot.setAttribute("aria-hidden", "true");
    stage.append(dot);
    const run = dot.animate(
      [
        { transform: `translate(${x0}px, ${y0}px) scale(0.6)`, opacity: 0 },
        { transform: `translate(${x0 + (x1 - x0) * 0.12}px, ${y0 + (y1 - y0) * 0.12}px) scale(1)`, opacity: 1, offset: 0.15 },
        { transform: `translate(${x1}px, ${y1}px) scale(1)`, opacity: 1, offset: 0.9 },
        { transform: `translate(${x1}px, ${y1}px) scale(0.6)`, opacity: 0 },
      ],
      { duration: kind === "ai" ? 820 : 1000, easing: EASE_IN_OUT },
    );
    run.onfinish = () => {
      dot.remove();
      land();
    };
  };

  const step = () => {
    tick++;
    // About one person for every seven reads: the gap is the point.
    if (tick % 7 === 3) {
      const from = people[peopleAt++ % people.length];
      send(from, "people", () => {
        nBack++;
        back.textContent = nf.format(nBack);
        gap.textContent = `${Math.round(nReads / nBack)} : 1`;
        bump(back);
      });
      return;
    }
    const from = ai[aiAt++ % ai.length];
    send(from, "ai", () => {
      nReads++;
      reads.textContent = nf.format(nReads);
      gap.textContent = `${Math.round(nReads / nBack)} : 1`;
      bump(reads);
    });
  };

  whileVisible(root, () => 520 + Math.random() * 380, step);
}

function startFeed(feed: HTMLElement, events: LiveEvent[]) {
  const counter = document.querySelector<HTMLElement>("[data-live-count]");
  const dot = feed.closest(".hp")?.querySelector<HTMLElement>(".hp__panel--live .hp__dot");
  let next = feed.children.length % events.length;

  const step = () => {
    const e = events[next];
    next = (next + 1) % events.length;
    feed.prepend(eventNode(e));
    while (feed.children.length > 6) feed.lastElementChild?.remove();
    if (counter) {
      const now = Number(counter.textContent) || 37;
      const drift = Math.round((Math.random() - 0.45) * 4);
      counter.textContent = String(Math.min(48, Math.max(29, now + drift)));
    }
    if (dot) dot.dataset.tick = dot.dataset.tick === "a" ? "b" : "a";
  };

  whileVisible(feed, () => FEED_MS, step);
}

export function startHomeMotion() {
  if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;

  const idea = document.querySelector<HTMLElement>("[data-idea]");
  if (idea) startIdea(idea);

  const preview = document.querySelector<HTMLElement>(".hp");
  document.documentElement.setAttribute("data-hm-started", "");
  if (preview) {
    const svg = preview.querySelector("[data-draw]");
    const counts = preview.querySelectorAll<HTMLElement>("[data-count]");
    const rows = preview.querySelector<HTMLElement>(".hp__lower");
    rows?.setAttribute("data-armed", "");
    onceVisible(preview, 0.15, () => {
      svg?.classList.add("is-drawing");
      counts.forEach(countUp);
      requestAnimationFrame(() => {
        rows?.classList.add("is-in");
        rows?.removeAttribute("data-armed");
      });
    });

    const feed = preview.querySelector<HTMLElement>("[data-feed]");
    const data = document.getElementById("hp-live")?.textContent;
    if (feed && data) {
      try {
        startFeed(feed, JSON.parse(data) as LiveEvent[]);
      } catch {
        // A malformed demo list only means the feed stays still.
      }
    }
  }

  document.querySelectorAll<HTMLElement>("[data-reveal]").forEach((el) => {
    const box = el.getBoundingClientRect();
    // Already on screen at load: leave it as it is rather than blank it and replay.
    if (box.top < window.innerHeight * 0.9) return;
    el.setAttribute("data-armed", "");
    onceVisible(el, 0.35, () => {
      el.classList.add("is-in");
      el.removeAttribute("data-armed");
    });
  });
}
