// @vitest-environment jsdom
/**
 * Replay recorder tests.
 *
 * In jsdom, like the other plugin tests: a recorder's whole job is reading the
 * DOM. The recorder is installed against a fake tracker whose `x` hands the
 * plugin a payload while `gate` is open, which is how the core says "I would
 * send from this page now". The server's decision is a stubbed `fetch`, and
 * every batch is caught at `sendBeacon`.
 *
 * Each install gets an endpoint of its own. A recorder cannot be uninstalled,
 * so the ones from earlier tests are still watching the document; their
 * batches go to their own endpoints and are left out.
 *
 * The last block plays the frames back through the dashboard's own player
 * code (`apps/web/src/app/people/ReplayPlayer.tsx`), so "the player draws
 * this" is checked against the player rather than against a copy of it.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { absCss, absSrcset, absUrl, IDLE_MS, maskText, MAX_FRAME_BYTES, MAX_MS } from "./replay.js";

interface Frame {
  type: number;
  timestamp: number;
  data: any;
}

let gate = true;
let installs = 0;
let endpoint = "";
let asked: string[] = [];
let bodies: { url: string; body: any }[] = [];

/** Let microtasks (the decision's promise chain, mutation callbacks) run. */
const settle = () => new Promise((r) => setTimeout(r, 0));

/** Install the recorder afresh, against a new fake tracker and endpoint. */
async function install() {
  installs += 1;
  const host = `https://mf.example.com/t${installs}/api/track`;
  endpoint = host + "/replay";
  Object.defineProperty(document, "currentScript", {
    configurable: true,
    get: () => ({ src: host + "/p/replay.js" }),
  });
  (globalThis as any).__mf = {
    x: (kind: string, o: any) => {
      if (gate && o.f) o.f({ s: 1, t: kind, u: location.href.replace(/#.*/, ""), v: "0.1.0" });
    },
    track: vi.fn(),
  };
  vi.resetModules();
  await import("./replay.js");
  await settle();
}

/** Every frame this test's recorder sent, after the page is hidden. */
function frames(): Frame[] {
  window.dispatchEvent(new Event("pagehide"));
  return bodies.filter((b) => b.url === endpoint).flatMap((b) => b.body.f);
}

const snapshotOf = (all: Frame[]) => all.find((f) => f.type === 2)!;
/** The serialised `<body>` of a snapshot. */
const bodyOf = (snap: Frame) => {
  const html = snap.data.node.childNodes.find((n: any) => n.tagName === "html");
  return html.childNodes.find((n: any) => n.tagName === "body");
};
const incremental = (all: Frame[], source: number) =>
  all.filter((f) => f.type === 3 && f.data.source === source);

/** The serialised node with this element id attribute, wherever it is. */
function nodeWithId(root: any, id: string): any {
  if (root.attributes && root.attributes.id === id) return root;
  for (const c of root.childNodes || []) {
    const hit = nodeWithId(c, id);
    if (hit) return hit;
  }
  return null;
}

beforeEach(() => {
  gate = true;
  asked = [];
  bodies = [];
  document.head.innerHTML = '<script data-site="1"></script>';
  document.body.innerHTML = "";
  window.history.replaceState({}, "", "/start");
  Object.defineProperty(navigator, "sendBeacon", {
    configurable: true,
    value: (url: string, body: string) => {
      bodies.push({ url, body: JSON.parse(body) });
      return true;
    },
  });
  (window as any).fetch = vi.fn((url: string, init?: any) => {
    if (init && init.method === "POST") {
      bodies.push({ url, body: JSON.parse(init.body) });
      return Promise.resolve({});
    }
    asked.push(url);
    return Promise.resolve({ json: () => Promise.resolve({ data: answerNow }) });
  });
  answerNow = { record: true, mask_text: false };
});

/** What the server decides for the next install. */
let answerNow: { record: boolean; mask_text?: boolean } = { record: true };

async function start(answer: { record: boolean; mask_text?: boolean } = { record: true }) {
  answerNow = answer;
  await install();
}

describe("the pure helpers", () => {
  it("masks every character but white space", () => {
    expect(maskText("Ana Lopes\n 12")).toBe("*** *****\n **");
  });

  it("makes URLs absolute and leaves fragments, data and full URLs alone", () => {
    const base = "https://example.com/docs/page";
    expect(absUrl("/a.png", base)).toBe("https://example.com/a.png");
    expect(absUrl("img/b.png", base)).toBe("https://example.com/docs/img/b.png");
    expect(absUrl("#grad", base)).toBe("#grad");
    expect(absUrl("data:image/png;base64,AA", base)).toBe("data:image/png;base64,AA");
    expect(absUrl("https://cdn.example/x.css", base)).toBe("https://cdn.example/x.css");
    expect(absSrcset("/a.png 1x, b.png 2x", base)).toBe(
      "https://example.com/a.png 1x, https://example.com/docs/b.png 2x",
    );
    expect(absCss(".x{background:url('../bg.png')} .y{mask:url(#m)}", base)).toBe(
      ".x{background:url('https://example.com/bg.png')} .y{mask:url(#m)}",
    );
  });
});

describe("the gates", () => {
  it("asks the server first, and records nothing when it says no", async () => {
    document.body.innerHTML = "<p>hello</p>";
    await start({ record: false });
    expect(asked).toHaveLength(1);
    expect(asked[0]).toBe(endpoint + "?s=1&u=" + encodeURIComponent("http://localhost:3000/start"));
    document.body.append(document.createElement("div"));
    await settle();
    expect(frames()).toEqual([]);
  });

  it("does not even ask from a page the core would not report", async () => {
    gate = false;
    await start();
    expect(asked).toEqual([]);
    expect(frames()).toEqual([]);
  });

  it("drops what it holds when the core stops reporting, and starts again with a snapshot", async () => {
    document.body.innerHTML = "<p id='p'>one</p>";
    await start();
    frames();
    bodies = [];

    gate = false;
    document.getElementById("p")!.textContent = "two";
    await settle();
    expect(frames()).toEqual([]);

    gate = true;
    window.history.pushState({}, "", "/again");
    const after = frames();
    expect(after.map((f) => f.type).slice(0, 2)).toEqual([4, 2]);
    expect(after[0].data.href).toBe("http://localhost:3000/again");
  });

  it("sends nothing at all when the snapshot is too large to keep", async () => {
    document.body.innerHTML = "<p></p>";
    document.querySelector("p")!.textContent = "x".repeat(MAX_FRAME_BYTES);
    await start();
    expect(frames()).toEqual([]);
  });
});

describe("the snapshot", () => {
  const PAGE = `
    <form>
      <input id="email" type="email" value="ana@example.com">
      <input id="pw" type="password" value="hunter2">
      <input id="hidden" type="hidden" value="csrf-token-1">
      <input id="cb" type="checkbox" checked>
      <textarea id="ta">secret note</textarea>
      <select id="sel"><option>Portugal</option><option selected>Spain</option></select>
      <input id="send" type="submit" value="Send">
    </form>
    <p id="pub" title="Greeting">Public text</p>
    <div data-mf-mask><span id="name" title="Ana">Ana Lopes</span></div>
    <div class="mf-block" id="blk"><b>card 4242</b></div>
    <iframe id="frame" src="https://widget.example/"></iframe>
    <script>var token = "abc123";</script><noscript>enable scripts</noscript>
    <a id="docs" href="/docs" onclick="steal()">Docs</a><a id="js" href="javascript:alert(1)">x</a>
    <img id="img" src="/a.png" srcset="/a.png 1x, /b.png 2x">
    <style id="css">.hero{background:url(/bg.png)}</style>`;

  it("never holds a value, a password, a script, a blocked or a masked text", async () => {
    document.body.innerHTML = PAGE;
    await start();
    const all = frames();
    expect(all[0]).toMatchObject({ type: 4, data: { href: "http://localhost:3000/start" } });
    const snap = snapshotOf(all);
    const text = JSON.stringify(snap);
    for (const secret of [
      "ana@example.com",
      "hunter2",
      "csrf-token-1",
      "secret note",
      "Ana Lopes",
      '"Ana"',
      "4242",
      "abc123",
      "enable scripts",
      "steal",
      "javascript:",
    ])
      expect(text).not.toContain(secret);

    const node = snap.data.node;
    expect(nodeWithId(node, "email").attributes.value).toBe("***************");
    expect(nodeWithId(node, "pw").attributes.value).toBeUndefined();
    expect(nodeWithId(node, "hidden").attributes.value).toBeUndefined();
    expect(nodeWithId(node, "cb").attributes.checked).toBeUndefined();
    expect(nodeWithId(node, "ta").childNodes[0].textContent).toBe("****** ****");
    expect(JSON.stringify(nodeWithId(node, "sel"))).not.toContain("selected");
    expect(nodeWithId(node, "send").attributes.value).toBe("Send");
    expect(nodeWithId(node, "pub").childNodes[0].textContent).toBe("Public text");
    expect(nodeWithId(node, "pub").attributes.title).toBe("Greeting");
    expect(nodeWithId(node, "name").attributes.title).toBe("***");
    expect(nodeWithId(node, "docs").attributes).toEqual({ id: "docs", href: "http://localhost:3000/docs" });
    expect(nodeWithId(node, "js").attributes.href).toBeUndefined();
    expect(nodeWithId(node, "img").attributes.srcset).toBe(
      "http://localhost:3000/a.png 1x, http://localhost:3000/b.png 2x",
    );
    const css = nodeWithId(node, "css");
    expect(css.attributes._cssText).toContain("url(http://localhost:3000/bg.png)");
    expect(css.childNodes).toEqual([]);
  });

  it("draws a blocked element and an embed as an empty box of their size", async () => {
    document.body.innerHTML = PAGE;
    await start();
    // A blocked box keeps no id attribute, so it is found through the body.
    const body = bodyOf(snapshotOf(frames()));
    const boxes: any[] = [];
    const walk = (n: any) => {
      if (n.needBlock) boxes.push(n);
      (n.childNodes || []).forEach(walk);
    };
    walk(body);
    expect(boxes).toHaveLength(2);
    expect(boxes[0]).toMatchObject({ tagName: "div", attributes: { class: "mf-block", rr_width: "0px" }, childNodes: [] });
    expect(boxes[1]).toMatchObject({ tagName: "div", childNodes: [] });
    expect(JSON.stringify(boxes[1])).not.toContain("widget.example");
  });

  it("keeps a script's place as an empty comment", async () => {
    document.body.innerHTML = "<p>a</p><script>secret()</script><p>b</p>";
    await start();
    const body = bodyOf(snapshotOf(frames()));
    expect(body.childNodes.map((n: any) => n.type)).toEqual([2, 5, 2]);
    expect(body.childNodes[1].textContent).toBe("");
  });

  it("masks every text when the site asks, and when the tag does", async () => {
    document.body.innerHTML = PAGE;
    await start({ record: true, mask_text: true });
    let node = snapshotOf(frames()).data.node;
    expect(nodeWithId(node, "pub").childNodes[0].textContent).toBe("****** ****");
    expect(nodeWithId(node, "pub").attributes.title).toBe("********");
    expect(nodeWithId(node, "send").attributes.value).toBe("****");
    // Stylesheets are not text.
    expect(nodeWithId(node, "css").attributes._cssText).toContain(".hero");

    bodies = [];
    document.head.innerHTML = '<script data-site="1" data-replay-mask-text></script>';
    await start({ record: true, mask_text: false });
    node = snapshotOf(frames()).data.node;
    expect(nodeWithId(node, "pub").childNodes[0].textContent).toBe("****** ****");
  });
});

describe("what changes", () => {
  it("writes added, removed, changed and re-attributed nodes as one mutation frame", async () => {
    document.body.innerHTML = '<ul id="list"><li id="a">one</li><li id="b">two</li></ul>';
    await start();
    frames();
    bodies = [];

    const list = document.getElementById("list")!;
    const li = document.createElement("li");
    li.innerHTML = "three <b>bold</b>";
    list.append(li);
    document.getElementById("a")!.firstChild!.textContent = "uno";
    document.getElementById("b")!.remove();
    list.setAttribute("class", "done");
    list.setAttribute("onclick", "steal()");
    await settle();

    const [m] = incremental(frames(), 0);
    expect(m.data.adds).toHaveLength(1);
    expect(m.data.adds[0].node.tagName).toBe("li");
    expect(m.data.adds[0].node.childNodes[1].tagName).toBe("b");
    expect(m.data.adds[0].nextId).toBeNull();
    expect(m.data.removes).toHaveLength(1);
    expect(m.data.texts).toEqual([{ id: expect.any(Number), value: "uno" }]);
    expect(m.data.attributes).toEqual([{ id: expect.any(Number), attributes: { class: "done" } }]);
  });

  it("masks and blocks what is added later, as the snapshot does", async () => {
    document.body.innerHTML = '<div data-mf-mask id="m"></div><div data-mf-block id="k"></div><p id="p"></p>';
    await start();
    frames();
    bodies = [];

    document.getElementById("m")!.innerHTML = "<span>Ana Lopes</span>";
    document.getElementById("k")!.innerHTML = "<span>card 4242</span>";
    // A type jsdom does not run, so the content stays text.
    const s = document.createElement("script");
    s.type = "text/x-template";
    s.textContent = "secret()";
    document.getElementById("p")!.append(s);
    await settle();

    const text = JSON.stringify(frames());
    expect(text).not.toContain("Ana Lopes");
    expect(text).not.toContain("4242");
    expect(text).not.toContain("secret");
    expect(text).toContain("*** *****");
  });

  it("sends a stylesheet written through the CSSOM", async () => {
    document.body.innerHTML = '<style id="s"></style>';
    await start();
    frames();
    bodies = [];
    const el = document.getElementById("s") as HTMLStyleElement;
    // A browser's sheet knows its element; jsdom's does not.
    Object.defineProperty(el.sheet, "ownerNode", { value: el });
    el.sheet!.insertRule(".late{color:red}");
    await new Promise((r) => setTimeout(r, 60));
    const [m] = incremental(frames(), 0);
    expect(m.data.attributes[0].attributes._cssText).toContain(".late");
  });

  it("records typing as its length only, and never in a password or a checkbox", async () => {
    document.body.innerHTML = '<input id="q"><input id="pw" type="password"><input id="cb" type="checkbox">';
    await start();
    const type = (id: string, v: string) => {
      const el = document.getElementById(id) as HTMLInputElement;
      if (el.type === "checkbox") el.checked = true;
      else el.value = v;
      el.dispatchEvent(new Event("input", { bubbles: true }));
    };
    type("q", "ana");
    type("q", "ana"); // the same length again says nothing new
    type("q", "ana@");
    type("pw", "hunter2");
    type("cb", "");
    const inputs = incremental(frames(), 5);
    expect(inputs.map((f) => f.data)).toEqual([
      { source: 5, id: expect.any(Number), text: "***", masked: true },
      { source: 5, id: expect.any(Number), text: "****", masked: true },
    ]);
  });

  it("records a click on the element clicked, and a click inside a blocked box on the box", async () => {
    document.body.innerHTML = '<button id="go">Go</button><div data-mf-block id="k"><span id="in">x</span></div>';
    await start();
    const click = (id: string) =>
      document
        .getElementById(id)!
        .dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: 12, clientY: 34, detail: 1 }));
    click("go");
    click("in");
    const all = frames();
    const body = bodyOf(snapshotOf(all));
    const [go, box] = body.childNodes.filter((n: any) => n.type === 2);
    expect(incremental(all, 2).map((f) => f.data)).toEqual([
      { source: 2, type: 2, id: go.id, x: 12, y: 34 },
      { source: 2, type: 2, id: box.id, x: 12, y: 34 },
    ]);
  });

  it("numbers the frames of a page across batches", async () => {
    document.body.innerHTML = "<p>a</p>";
    await start();
    frames();
    document.body.append(document.createElement("hr"));
    await settle();
    frames();
    const mine = bodies.filter((b) => b.url === endpoint);
    const qs = mine.map((b) => [b.body.q, b.body.f.length]);
    expect(qs[0][0]).toBe(0);
    expect(qs[1][0]).toBe(qs[0][1]);
    expect(mine[0].body).toMatchObject({ s: 1, u: "http://localhost:3000/start", v: "0.1.0" });
  });

  it("batches pointer positions, and reads a scrolled box once per pause", async () => {
    document.body.innerHTML = '<div id="box" style="overflow:auto"><p>long</p></div>';
    await start();
    const box = document.getElementById("box")!;
    document.body.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 3.4, clientY: 7.6 }));
    box.dispatchEvent(new Event("scroll"));
    box.dispatchEvent(new Event("scroll"));
    document.dispatchEvent(new Event("scroll"));
    await new Promise((r) => setTimeout(r, 120));

    const all = frames();
    const [moves] = incremental(all, 1);
    expect(moves.data.positions).toEqual([{ x: 3, y: 8, id: expect.any(Number), timeOffset: expect.any(Number) }]);
    expect(moves.data.positions[0].timeOffset).toBeLessThanOrEqual(0);
    const scrolls = incremental(all, 3).map((f) => f.data.id);
    const snap = snapshotOf(all).data.node;
    // One reading for the box however many events it fired, and one for the page.
    expect(scrolls.sort()).toEqual([snap.id, nodeWithId(snap, "box").id].sort());
  });

  it("ends the recording after the idle limit, and after its longest length", async () => {
    document.body.innerHTML = "<p id='p'>a</p>";
    await start();
    frames();
    bodies = [];
    const now = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(now + IDLE_MS + 1);
    document.getElementById("p")!.textContent = "b";
    await settle();
    document.body.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    expect(frames()).toEqual([]);
    clock.mockRestore();

    await start();
    frames();
    bodies = [];
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + MAX_MS + 1);
    document.body.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    expect(frames()).toEqual([]);
  });

  it("writes a new meta frame when the page address changes in place", async () => {
    await start();
    window.history.pushState({}, "", "/pricing");
    const metas = frames().filter((f) => f.type === 4);
    expect(metas.map((f) => f.data.href)).toEqual(["http://localhost:3000/start", "http://localhost:3000/pricing"]);
  });
});

/* against the dashboard's player */

const proc: any = (globalThis as any).process;
const fs = proc.getBuiltinModule("node:fs");
const path = proc.getBuiltinModule("node:path");
const here = path.dirname(proc.getBuiltinModule("node:url").fileURLToPath(import.meta.url));
const playerFile = path.resolve(here, "../../../../apps/web/src/app/people/ReplayPlayer.tsx");
const esbuild = path.resolve(here, "../../node_modules/esbuild/bin/esbuild");
const havePlayer = fs.existsSync(playerFile) && fs.existsSync(esbuild);

/**
 * The player's decoding half, compiled from its own source: everything from
 * "the recorded format" to "the timeline", which is the `Reconstruction`
 * class and what it uses. esbuild runs as its own process because its
 * JavaScript API refuses to start inside jsdom.
 */
function loadPlayer(): any {
  const source: string = fs.readFileSync(playerFile, "utf8");
  const from = source.indexOf("/* ── the recorded format");
  const to = source.indexOf("/* ── the timeline");
  if (from < 0 || to < from) throw new Error("ReplayPlayer.tsx no longer has the sections this test reads");
  const js = proc
    .getBuiltinModule("node:child_process")
    .execFileSync(esbuild, ["--loader=ts"], {
      input: source.slice(from, to).replace(/^export /gm, ""),
      encoding: "utf8",
    });
  return new Function(js + "\nreturn Reconstruction;")();
}

/**
 * Play frames the way `ReplayStage.apply` does: a snapshot rebuilds, and the
 * three sources that change the page are applied. Mouse moves, clicks and
 * viewport changes draw on the stage, not in the page.
 */
function play(all: Frame[]): Document {
  const Reconstruction = loadPlayer();
  const doc = document.implementation.createHTMLDocument("");
  const recon = new Reconstruction(doc);
  for (const e of [...all].sort((a, b) => a.timestamp - b.timestamp)) {
    if (e.type === 2) recon.snapshot(e.data.node);
    else if (e.type === 3 && e.data.source === 0) recon.mutate(e.data);
    else if (e.type === 3 && e.data.source === 3) recon.scroll(e.data);
    else if (e.type === 3 && e.data.source === 5) recon.input(e.data);
  }
  expect([...recon.skipped.keys()]).toEqual([]);
  return doc;
}

/** Tags, attributes and text, without comments: what a page looks like. */
function shape(n: Node): string {
  if (n.nodeType === 3) return n.textContent || "";
  if (n.nodeType !== 1) return "";
  const el = n as Element;
  const attrs = [...el.attributes].map((a) => ` ${a.name}="${a.value}"`).sort().join("");
  return `<${el.tagName.toLowerCase()}${attrs}>${[...el.childNodes].map(shape).join("")}</${el.tagName.toLowerCase()}>`;
}

describe.skipIf(!havePlayer)("against the dashboard's player", () => {
  it("rebuilds the page from the snapshot, and keeps it in step with every change", async () => {
    document.body.innerHTML =
      '<main><h1 title="Docs">Hello</h1><ul id="list"><li>one</li><li id="two">two</li></ul>' +
      '<p class="a">text <b>bold</b></p><svg viewBox="0 0 2 2"><circle r="1"></circle></svg></main>';
    await start();

    const list = document.getElementById("list")!;
    const zero = document.createElement("li");
    zero.textContent = "zero";
    list.prepend(zero);
    const three = document.createElement("li");
    three.innerHTML = "three <i>it</i>";
    list.append(three);
    document.getElementById("two")!.remove();
    document.querySelector("h1")!.firstChild!.textContent = "Hello again";
    document.querySelector("p")!.setAttribute("class", "b");
    document.querySelector("p")!.removeAttribute("class");
    const box = document.createElement("section");
    box.innerHTML = "<div><span>nested</span></div>";
    document.querySelector("main")!.insertBefore(box, document.querySelector("p"));
    await settle();
    // A second round, after the first frame was written.
    window.dispatchEvent(new Event("pagehide"));
    zero.after(document.createElement("hr"));
    box.remove();
    await settle();

    const doc = play(frames());
    expect(shape(doc.body)).toBe(shape(document.body));
    expect(doc.querySelector("circle")!.namespaceURI).toBe("http://www.w3.org/2000/svg");
  });

  it("draws a masked field and a blocked box the way the player marks them", async () => {
    document.body.innerHTML =
      '<input id="q" value="ana"><div data-mf-block style="width:40px"><b>card 4242</b></div>' +
      '<style>.x{color:red}</style>';
    await start();
    const q = document.getElementById("q") as HTMLInputElement;
    q.value = "ana@x";
    q.dispatchEvent(new Event("input", { bubbles: true }));

    const doc = play(frames());
    const field = doc.getElementById("q") as HTMLInputElement;
    expect(field.value).toBe("•••••");
    expect(field.getAttribute("data-mf-redacted")).toBe("true");
    const blocked = doc.querySelector("[data-mf-blocked]") as HTMLElement;
    expect(blocked.childNodes).toHaveLength(0);
    expect(blocked.style.width).toBe("0px");
    expect(doc.body.innerHTML).not.toContain("4242");
    expect([...doc.querySelectorAll("style")].map((s) => s.textContent)).toContain(".x{color:red}");
  });
});
