import { runInNewContext } from "node:vm";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import micaforge, { type MicaforgeOptions } from "./index.js";

const setup = (options: MicaforgeOptions) => {
  const calls = { injectScript: vi.fn(), addMiddleware: vi.fn(), updateConfig: vi.fn() };
  (micaforge(options).hooks["astro:config:setup"] as (o: unknown) => void)(calls);
  return calls;
};

it("injects a loader that adds the tag once and reports page changes", () => {
  const { injectScript, addMiddleware } = setup({ siteKey: 3, plugins: ["track404"], tracker: { exclude: ["</script>"] } });
  const [stage, code] = injectScript.mock.calls[0]!;
  expect(stage).toBe("head-inline");
  expect(code).not.toContain("</script>");
  expect(addMiddleware).not.toHaveBeenCalled();

  const tags: Record<string, string>[] = [];
  const pageview = vi.fn();
  let load = () => {};
  const window: Record<string, unknown> = {};
  const location = { pathname: "/", search: "" };
  const document = {
    createElement: () => {
      const attributes: Record<string, string> = {};
      return { attributes, setAttribute: (k: string, v: string) => (attributes[k] = v) };
    },
    head: { appendChild: (s: { attributes: Record<string, string> }) => tags.push(s.attributes) },
    addEventListener: (_: string, f: () => void) => (load = f),
  };
  runInNewContext(code, { window, document, location });
  runInNewContext(code, { window, document, location });
  expect(tags).toEqual([
    { src: "https://api.micaforge.com/mf.js", "data-site": "3", "data-host": "https://api.micaforge.com", "data-spa": "false", "data-404": "true", "data-exclude": "</script>" },
  ]);

  window["micaforge"] = { pageview };
  load();
  expect(pageview).not.toHaveBeenCalled();
  location.pathname = "/about/";
  load();
  expect(pageview).toHaveBeenCalledTimes(1);
});

it("refuses a site id that is not one", () => {
  expect(() => micaforge({ siteKey: "" })).toThrow(/siteKey/);
});

it("adds the middleware only when asked", () => {
  const { addMiddleware, updateConfig } = setup({ siteKey: 3, crawlers: true });
  expect(addMiddleware).toHaveBeenCalledWith({ entrypoint: "@micaforge/astro/middleware", order: "pre" });
  expect(updateConfig.mock.calls[0]![0].vite.define).toEqual({ __MICAFORGE__: '{"host":"https://api.micaforge.com","siteId":3}' });
});

const GPTBOT = "Mozilla/5.0 (compatible; GPTBot/1.2; +https://openai.com/gptbot)";
const visit = async (userAgent: string, isPrerendered = false) => {
  const { onRequest } = await import("./middleware.js");
  const request = new Request("https://example.com/docs?a=1", { headers: { "user-agent": userAgent, "x-forwarded-for": "203.0.113.9" } });
  const page = new Response("x", { status: 404, headers: { "content-type": "text/html" } });
  expect(await onRequest({ request, isPrerendered, locals: {} } as never, async () => page)).toBe(page);
};

beforeEach(() => {
  vi.stubGlobal("__MICAFORGE__", { host: "https://collect.example", siteId: 3 });
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 202 })));
  vi.stubEnv("MICAFORGE_INGEST_KEY", "key");
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

it("reports a crawler, and nothing else", async () => {
  await visit("Mozilla/5.0 Chrome/140.0");
  await visit(GPTBOT, true);
  expect(fetch).not.toHaveBeenCalled();
  await visit(GPTBOT);
  await vi.waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
  const [url, init] = vi.mocked(fetch).mock.calls[0]!;
  expect(String(url)).toBe("https://collect.example/api/log/edge");
  expect(JSON.parse(String(init!.body))).toMatchObject({
    site_id: 3,
    agent_events: [{ user_agent: GPTBOT, hostname: "example.com", pathname: "/docs", querystring: "a=1", status: 404, ip: "203.0.113.9" }],
  });
});
