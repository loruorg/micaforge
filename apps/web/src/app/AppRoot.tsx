/**
 * The dashboard frame: the left navigation, the live counts, and the controls
 * that belong to every screen rather than to any one of them.
 *
 * What lives up here is exactly what is true on every screen: the date range,
 * the audience (people, AI crawlers or both), the filters, and export. Screens
 * that repeat one of those controls in their own header are not fighting this
 * bar; they drive the same settings, so changing either changes both.
 *
 * The live counts poll on their own clock and stop entirely when the tab is
 * hidden. Nobody's ClickHouse should be answering a question for a window
 * nobody is looking at.
 */
import type { ReactNode } from "react";
import { Suspense, lazy, useEffect, useState } from "react";
import { Link, Outlet, useLocation } from "react-router";
import { useQuery } from "@tanstack/react-query";
import * as RPopover from "@radix-ui/react-popover";

import { api } from "../lib/api";
import type { Realtime } from "../lib/api";
import { AppShell } from "../components/react/AppShell";
import { FilterBar } from "../components/react/FilterBar";
import { ExportMenu } from "../components/react/ExportMenu";
import { IconSettings } from "../components/react/icons";
import { ReportBar, controlsFor } from "./ReportBar";
import type { Controls } from "./ReportBar";
import { useAuth, useSite } from "./providers";

/**
 * The feedback dialog is fetched the first time someone opens it. Most
 * sessions never do, so its code stays out of the first download.
 */
const FeedbackDialog = lazy(() => import("./feedback/FeedbackDialog"));

/* ── the tab's own attention ─────────────────────────────────────────────── */

/** True while this document is not the one on screen. */
function useHidden(): boolean {
  const [hidden, setHidden] = useState(
    () => typeof document !== "undefined" && document.visibilityState === "hidden",
  );
  useEffect(() => {
    const on = () => setHidden(document.visibilityState === "hidden");
    document.addEventListener("visibilitychange", on);
    return () => document.removeEventListener("visibilitychange", on);
  }, []);
  return hidden;
}

const LIVE_POLL_MS = 10_000;

/* ── the signed-in user ──────────────────────────────────────────────────── */

/**
 * The account button: the user's account, the instance, feedback, and sign out.
 *
 * Feedback is offered from this menu because the menu is the one control
 * present on every screen of the dashboard. The dialog itself is mounted by
 * the caller, beside the popover rather than inside it, so closing the menu
 * does not close the dialog.
 */
function AccountKey({ onFeedback }: { onFeedback: () => void }) {
  const { user, isSignedOut, signOut } = useAuth();
  const [open, setOpen] = useState(false);

  if (isSignedOut) {
    return (
      <Link className="mfs-key" to="/app/login">
        <span className="mfs-key__label">Sign in</span>
      </Link>
    );
  }

  /* A placeholder character is not an identity. Until the account loads, the
     button is the settings icon alone: never a literal question mark, which
     reads as a broken control rather than as a signed-in user. */
  const who = (user?.name || user?.email || "").trim();
  const initial = who ? who.charAt(0).toUpperCase() : null;

  return (
    <RPopover.Root open={open} onOpenChange={setOpen}>
      <RPopover.Trigger asChild>
        <button
          type="button"
          className="mfs-key mfs-key--who"
          aria-label={user ? `Account: ${user.name || user.email}` : "Account"}
        >
          <IconSettings size={14} />
          {initial ? (
            <span className="mfs-key__label mfs-key__label--who">{initial}</span>
          ) : null}
        </button>
      </RPopover.Trigger>
      <RPopover.Portal>
        <RPopover.Content className="mfs-slip-panel mfs-menu" sideOffset={8} align="end" collisionPadding={12}>
          {user ? (
            <p className="mfs-menu__note">
              Signed in as <span className="mf-data">{user.email}</span>
            </p>
          ) : null}
          <Link className="mfs-menu__item" to="/app/settings" onClick={() => setOpen(false)}>
            <span className="mfs-menu__item-name">Your account</span>
            <span className="mfs-menu__item-note">Profile, sign-in, organisation, API keys.</span>
          </Link>
          <Link className="mfs-menu__item" to="/app/admin" onClick={() => setOpen(false)}>
            <span className="mfs-menu__item-name">This instance</span>
            <span className="mfs-menu__item-note">Storage, jobs and users on this server.</span>
          </Link>
          <button
            type="button"
            className="mfs-menu__item"
            onClick={() => {
              setOpen(false);
              onFeedback();
            }}
          >
            <span className="mfs-menu__item-name">Send feedback</span>
            <span className="mfs-menu__item-note">Report a bug or a problem, or ask for a feature.</span>
          </button>
          <button
            type="button"
            className="mfs-menu__item"
            onClick={() => {
              setOpen(false);
              void signOut();
            }}
          >
            <span className="mfs-menu__item-name">Sign out</span>
          </button>
        </RPopover.Content>
      </RPopover.Portal>
    </RPopover.Root>
  );
}

/* ── the controls in the top bar ─────────────────────────────────────────── */

/** The screen a path is on: `/app/<site>/<screen>/…`, or "" for the dashboard. */
export function channelOf(pathname: string): string {
  const parts = pathname.split("/").filter(Boolean);
  return parts.length >= 3 ? (parts[2] as string) : "";
}

/**
 * Which table the export button would export. The top bar cannot see what a
 * screen is showing, but it knows which screen is open, and that is the name
 * the server wants.
 */
const EXPORTABLE = new Set([
  "pages",
  "sources",
  "locations",
  "devices",
  "events",
  "goals",
  "funnels",
  "journeys",
  "retention",
  "performance",
  "errors",
  "sessions",
  "visitors",
  "agents",
  "citation-gap",
  "policy",
  "content-decay",
]);

const reportFor = (channel: string): string => (EXPORTABLE.has(channel) ? channel : "overview");

function TopControls({ screen, controls }: { screen: string; controls: Controls }) {
  const [feedback, setFeedback] = useState(false);
  /* Mounted from the first open on, so closing it keeps its code and lets
     the dialog finish closing rather than vanishing mid-step. */
  const [feedbackUsed, setFeedbackUsed] = useState(false);

  return (
    <>
      {controls.filters ? <FilterBar /> : null}
      {controls.export ? <ExportMenu report={reportFor(screen)} /> : null}
      <AccountKey
        onFeedback={() => {
          setFeedbackUsed(true);
          setFeedback(true);
        }}
      />
      {feedbackUsed ? (
        <Suspense fallback={null}>
          <FeedbackDialog open={feedback} onOpenChange={setFeedback} />
        </Suspense>
      ) : null}
    </>
  );
}

/* ── the frame ───────────────────────────────────────────────────────────── */

export function AppRoot({ children }: { children?: ReactNode }) {
  const { siteId, domain, notFound, requested } = useSite();
  const { pathname } = useLocation();
  const hidden = useHidden();
  const screen = channelOf(pathname);
  const controls = siteId == null ? {} : controlsFor(screen);

  const live = useQuery({
    // The same key the Realtime screen reads on, so one poll feeds both rather
    // than two clocks asking the same question out of step.
    queryKey: ["stats", "realtime", siteId ?? null, "5m", "all", "[]"],
    enabled: siteId != null,
    queryFn: () =>
      api
        .get<Realtime>("/api/stats/realtime", { site: siteId as number, audience: "all" })
        .then((r) => r.data),
    refetchInterval: hidden ? false : LIVE_POLL_MS,
    refetchIntervalInBackground: false,
    staleTime: 0,
    retry: false,
  });

  return (
    <AppShell
      siteDomain={domain}
      liveHumans={live.data?.visitors_now ?? 0}
      liveAgents={live.data?.agents_now ?? 0}
      right={<TopControls screen={screen} controls={controls} />}
    >
      {notFound ? (
        <div className="mf-empty mf-empty--error" role="alert">
          <h3 className="mf-empty__title">No site at this address</h3>
          <p className="mf-empty__body">
            Nothing on this account answers to <span className="mf-data">{requested}</span>. It may
            have been removed, or the address may name a site you cannot read.
          </p>
          <div className="mf-empty__action">
            <Link className="mf-btn mf-btn--key" to="/app">
              <span className="mf-btn__label">Choose a site</span>
            </Link>
          </div>
        </div>
      ) : (
        <>
          <ReportBar controls={controls} />
          {children ?? <Outlet />}
        </>
      )}
    </AppShell>
  );
}

export default AppRoot;
