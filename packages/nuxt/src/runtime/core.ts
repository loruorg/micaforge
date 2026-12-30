/**
 * The parts of the Nuxt integration that do not need Nuxt: the tracker tag's attributes,
 * the router-driven pageviews, the `useMicaforge()` calls and the reactive flag binding.
 *
 * They live apart from the files that import `#imports` so they can be tested without a
 * Nuxt app, and so the module (build time) and the plugins (run time) share one copy of
 * the attribute rules.
 */
import { tagAttributes, type PluginName, type TrackerOptions } from "@micaforge/sdk/tag";
import type { FlagRecord, FlagsClient, PageviewOverrides, PropValue, Props } from "@micaforge/sdk";
import { computed, type ComputedRef, type Ref } from "vue";

/** Flag settings for `useFlag()`. */
export interface FlagOptions {
  /** values rendered into the first paint, keyed by flag key: `true`, a variant name, or a record */
  bootstrap?: Record<string, boolean | string | FlagRecord>;
  /** the environment the app runs in, such as `production` */
  environment?: string;
  /** attributes the flags' conditions test, such as `{ plan: "pro" }` */
  context?: Record<string, PropValue>;
  /** how long an answer is reused, in ms. Default 60000. */
  ttlMs?: number;
  /** send evaluation and exposure counts. Default true. */
  stats?: boolean;
}

/** What the module writes to `runtimeConfig.public.micaforge`, and the plugins read. */
export interface PublicConfig {
  siteKey: string;
  host: string;
  scriptSrc: string;
  enabled: boolean;
  /** report route changes from the Nuxt router (and switch the tracker's own listener off) */
  routeTracking: boolean;
  plugins: Partial<Record<PluginName, boolean>>;
  tracker: TrackerOptions;
  flags: FlagOptions;
}

/**
 * The tracker's `<script>` for `useHead`, or `null` when there is nothing to load (the
 * module is disabled, or has no site or host).
 */
export function trackerScript(config: PublicConfig): Record<string, string | boolean> | null {
  const attributes = config.enabled ? tagAttributes({ ...config, spa: !config.routeTracking }) : null;
  return attributes && { key: "micaforge", ...attributes };
}

/* ------------------------------------------------------------------ calls */

/** What `useMicaforge()` returns. Every method is safe during server rendering, where it does nothing. */
export interface MicaforgeApi {
  /** a custom event: `track("signup", { plan: "pro" })` */
  track(name: string, props?: Props): void;
  /** a pageview; the router already reports route changes, so this is for anything else */
  pageview(overrides?: PageviewOverrides): void;
  /** attach a stable id (and traits) to following events; flags follow the id too */
  identify(id: string, traits?: Props): void;
  /** record traits on the profile without changing the id */
  setTraits(traits: Props): void;
  /** merge default properties into every following event */
  setProps(props: Props): void;
  optOut(): void;
  optIn(): void;
  isOptedOut(): boolean;
  /** report pending engagement time now */
  flush(): void;
}

/**
 * The calls, through the tracker's own queue convention: `micaforge("event", name,
 * props)`. Before the deferred tag has run, the first call installs the documented queue
 * stub and the tracker replays it when it starts, so nothing called early is lost.
 */
export function createApi(getWindow: () => any, onIdentify?: (id: string) => void): MicaforgeApi {
  const call = (...args: unknown[]) => {
    try {
      const w = getWindow();
      if (!w) return;
      if (typeof w.micaforge != "function") {
        const stub: any = function (...a: unknown[]) {
          (stub.q = stub.q || []).push(a);
        };
        w.micaforge = stub;
      }
      w.micaforge(...args);
    } catch {}
  };
  return {
    track: (name, props) => call("event", name, props),
    pageview: (overrides) => call("pageview", overrides),
    identify: (id, traits) => {
      call("identify", id, traits);
      if (onIdentify) onIdentify(id);
    },
    setTraits: (traits) => call("setTraits", traits),
    setProps: (props) => call("setProps", props),
    optOut: () => call("optOut"),
    optIn: () => call("optIn"),
    isOptedOut: () => {
      try {
        const w = getWindow();
        if (!w) return false;
        if (w.micaforge && w.micaforge.mf) return !!w.micaforge.isOptedOut();
        return w.localStorage.getItem("mf-opt-out") == "1";
      } catch {
        return false;
      }
    },
    flush: () => call("flush"),
  };
}

/* ----------------------------------------------------------------- routes */

/** The slice of Vue Router this needs. */
export interface RouterLike {
  afterEach(guard: (to: unknown, from: unknown, failure?: unknown) => unknown): () => void;
}

/**
 * Report a pageview after every completed navigation that changed the address.
 *
 * The rule is the tracker's own SPA rule, so switching from its history listener to the
 * router changes nothing in the numbers: the address is the URL without its hash (unless
 * `hash`), a navigation that lands on the same address sends nothing, and a failed or
 * aborted navigation sends nothing. The first address is the one the tracker reports when
 * it starts, so it is never sent from here; and while the deferred tag has not started yet
 * nothing is sent either, because the tracker's first pageview will report wherever the
 * visitor is by then.
 */
export function trackRoutes(router: RouterLike, win: any, hash: boolean): () => void {
  const address = () => {
    const href = String((win.location || {}).href || "");
    return hash ? href : href.split("#")[0];
  };
  let last = address();
  return router.afterEach((_to, _from, failure) => {
    if (failure) return;
    try {
      const now = address();
      if (now == last) return;
      last = now;
      const mf = win.micaforge;
      if (mf && mf.mf) mf.pageview();
    } catch {}
  });
}

/* ------------------------------------------------------------------ flags */

/** A bootstrap map as flag records. */
export function normaliseBootstrap(raw: FlagOptions["bootstrap"]): Record<string, FlagRecord> {
  const out: Record<string, FlagRecord> = {};
  for (const key of Object.keys(raw || {})) {
    const v = (raw as Record<string, boolean | string | FlagRecord>)[key];
    if (v && typeof v == "object") out[key] = { ...v, key };
    else if (typeof v == "string") out[key] = { key, enabled: true, variant: v };
    else out[key] = { key, enabled: !!v };
  }
  return out;
}

/** What `useFlag()` returns: read-only and reactive. */
export interface FlagBinding {
  record: ComputedRef<FlagRecord>;
  enabled: ComputedRef<boolean>;
  variant: ComputedRef<string | undefined>;
  payload: ComputedRef<PropValue | undefined>;
}

/** The reactive view of one flag over the shared state. */
export function bindFlag(state: Ref<Record<string, FlagRecord>>, key: string, fallback: boolean): FlagBinding {
  const record = computed<FlagRecord>(() => state.value[key] || { key, enabled: fallback });
  return {
    record,
    enabled: computed(() => !!record.value.enabled),
    variant: computed(() => (record.value.enabled && record.value.variant) || undefined),
    payload: computed(() => record.value.payload),
  };
}

/**
 * Feed a flag client's answers into the shared state, once the app is ready.
 *
 * The state starts as the server rendered it (the bootstrap), on the server and on the
 * client alike, so hydration sees the same value on both sides; the client's answers are
 * applied only after `ready` has fired, which the Nuxt glue wires to `onNuxtReady`. The
 * first read of the key goes through the client so it is counted as an exposure.
 */
export function connectFlag(client: FlagsClient, state: Ref<Record<string, FlagRecord>>, key: string, ready: (fn: () => void) => void): void {
  ready(() => {
    try {
      client.get(key);
      client
        .load()
        .then((all) => {
          state.value = { ...state.value, ...all };
        })
        .catch(() => {});
    } catch {}
  });
}
