import { afterEach, expect, it, vi } from "vitest";
import { onRouteDidUpdate } from "./client.js";
import plugin, { validateOptions, type PluginOptions } from "./index.js";

const tag = (options: PluginOptions) => plugin({}, options).injectHtmlTags().headTags[0]!.attributes;
const validate = (options: object) => validateOptions({ options: options as PluginOptions });

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("puts the tag in the head, with page changes left to the client module", () => {
  expect(tag({ siteKey: 3 })).toEqual({
    src: "https://api.micaforge.com/mf.js",
    defer: true,
    "data-site": "3",
    "data-host": "https://api.micaforge.com",
    "data-spa": "false",
  });
  expect(tag({ siteKey: "3", host: "https://a.example/", plugins: ["track404", "copy"], tracker: { exclude: ["/internal/**"] } })).toMatchObject({
    src: "https://a.example/mf.js",
    "data-404": "true",
    "data-copy": "true",
    "data-exclude": "/internal/**",
  });
});

it("stops the build on a site id that is not one", () => {
  expect(() => validate({})).toThrow(/siteKey/);
  expect(() => validate({ siteKey: "mf_1" })).toThrow(/siteKey/);
  expect(validate({ siteKey: 3 })).toEqual({ siteKey: 3 });
});

it("reports a page change once, and not the first page or a jump to a heading", () => {
  vi.useFakeTimers();
  const pageview = vi.fn();
  vi.stubGlobal("micaforge", { pageview });
  const at = (pathname: string, search = "") => ({ pathname, search });
  onRouteDidUpdate({ location: at("/docs"), previousLocation: null });
  onRouteDidUpdate({ location: at("/docs"), previousLocation: at("/docs") });
  vi.runAllTimers();
  expect(pageview).not.toHaveBeenCalled();
  onRouteDidUpdate({ location: at("/docs/install"), previousLocation: at("/docs") });
  vi.runAllTimers();
  expect(pageview).toHaveBeenCalledTimes(1);
});

it("does nothing when the tracker did not load", () => {
  vi.useFakeTimers();
  onRouteDidUpdate({ location: { pathname: "/b", search: "" }, previousLocation: { pathname: "/a", search: "" } });
  expect(() => vi.runAllTimers()).not.toThrow();
});
