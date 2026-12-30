import { expect, it } from "vitest";
import plugin, { validateOptions, type PluginOptions } from "./index.js";

const tag = (options: PluginOptions) => plugin({}, options).injectHtmlTags().headTags[0]!.attributes;
const validate = (options: object) => validateOptions({ options: options as PluginOptions });

it("puts the tag in the head", () => {
  expect(tag({ siteKey: 3 })).toEqual({
    src: "https://api.micaforge.com/mf.js",
    defer: true,
    "data-site": "3",
    "data-host": "https://api.micaforge.com",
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
