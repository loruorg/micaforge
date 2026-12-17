/**
 * THE INSTANCE: the self-host admin screen.
 *
 * Whoever runs this instance is the person who has to answer for the disk it is
 * filling and the queue it is draining, so the storage and job panels report in
 * the units they will actually have to act on: bytes on disk per table, and the
 * age of the oldest job nobody has picked up.
 *
 * A reader without the instance-admin role sees one plain panel saying so. It
 * is not an error, and it is not dressed as one.
 */
import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  Empty,
  Panel,
  PanelHead,
  Readout,
  Sheet,
  type Channel,
  type Column,
} from "../../components/react/ui";
import { IconReplay } from "../../components/react/icons";
import { ApiError, api } from "../../lib/api";
import { ago, bytes, compact, num } from "../../lib/format";
import { useAuth } from "../providers";
import { FeedbackTriage } from "../feedback/FeedbackTriage";
import {
  Foot,
  Note,
  QueryState,
  Result,
  Status,
  TextInput,
  errText,
} from "./SettingsLayout";
import "../../styles/app/settings.css";

/* ── what the admin endpoints answer ─────────────────────────────────────── */

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };

interface StatsWire {
  version: string;
  self_hosted: boolean;
  registration_open: boolean;
  mail_enabled: boolean;
  retention_days: number;
  replay_retention_days: number;
  counts: { users: number; organizations: number; sites: number; public_sites: number };
  /** Rows stored per ClickHouse table, from part metadata. */
  events: { human: number; agent: number; bot: number; replay: number; errors: number; pages_indexed: number };
  clickhouse: { database: string; bytes_on_disk: number; reachable: boolean };
  stores: { postgres: boolean; redis: boolean };
  jobs: { status: string; count: number }[];
}

interface StorageTable {
  table: string;
  rows: number;
  bytes_on_disk: number;
  uncompressed_bytes: number;
  parts: number;
  /** Uncompressed over on-disk bytes; null when nothing is stored. */
  compression_ratio: number | null;
}

interface ClickhouseWire {
  database: string;
  tables: StorageTable[];
  total_rows: number;
  total_bytes_on_disk: number;
  retention_days: number;
  replay_retention_days: number;
}

interface Job {
  id: string;
  kind: string;
  payload: JsonValue;
  run_at: string;
  attempts: number;
  status: string;
  locked_by: string | null;
  locked_at: string | null;
}

interface JobsWire {
  counts: { status: string; count: number }[];
  backlog: { oldest_due_at: string | null; lag_seconds: number | null };
  kinds: { kind: string; timeout_seconds: number; failure_is_loud: boolean }[];
  running: Job[];
  /** At most 25 of the parked failures. */
  failed: Job[];
  max_attempts: number;
}

interface AdminUser {
  id: string;
  email: string;
  name: string;
  email_verified: boolean;
  totp_enabled: boolean;
  created_at: string;
  organizations: number;
  owns: number;
  instance_admin: boolean;
}

interface AdminOrg {
  id: string;
  name: string;
  slug: string;
  owner_id: string;
  created_at: string;
  members: number;
  sites: number;
}

interface AdminSiteWire {
  id: string;
  site_id: number;
  org_id: string;
  domain: string;
  name: string;
  timezone: string;
  public: boolean;
  created_at: string;
}

type AdminSite = AdminSiteWire & { org: string };

function countOf(rows: JobsWire["counts"], status: string): number {
  return rows.find((r) => r.status === status)?.count ?? 0;
}

/** Keeps a search box from asking the server on every keystroke. */
function useDebounced<T>(value: T, ms = 250): T {
  const [held, setHeld] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setHeld(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return held;
}

export function AdminScreen() {
  const qc = useQueryClient();
  const { user } = useAuth();
  const [userQ, setUserQ] = useState("");
  const q = useDebounced(userQ);

  const overview = useQuery({
    queryKey: ["admin", "overview"],
    queryFn: () =>
      api.get<StatsWire>("/api/admin/stats").then((r) => r.data),
    retry: false,
  });

  const forbidden = overview.error instanceof ApiError && overview.error.status === 403;

  const storage = useQuery({
    queryKey: ["admin", "storage"],
    queryFn: () =>
      api.get<ClickhouseWire>("/api/admin/clickhouse").then((r) => r.data.tables),
    enabled: !forbidden,
  });

  const jobs = useQuery({
    queryKey: ["admin", "jobs"],
    queryFn: () =>
      api.get<JobsWire>("/api/admin/jobs").then((r) => ({
        pending: countOf(r.data.counts, "pending"),
        running: countOf(r.data.counts, "running"),
        failed: countOf(r.data.counts, "failed"),
        oldest_pending_at: r.data.backlog.oldest_due_at,
        failedJobs: r.data.failed,
      })),
    enabled: !forbidden,
    refetchInterval: 15_000,
  });

  const users = useQuery({
    queryKey: ["admin", "users", q],
    queryFn: () =>
      api
        .get<{ users: AdminUser[]; total: number }>(`/api/admin/users?limit=50&q=${encodeURIComponent(q)}`)
        .then((r) => r.data.users),
    enabled: !forbidden,
  });

  const orgs = useQuery({
    queryKey: ["admin", "orgs"],
    queryFn: () =>
      api.get<{ organizations: AdminOrg[]; total: number }>("/api/admin/orgs?limit=50").then((r) => r.data.organizations),
    enabled: !forbidden,
  });

  const sites = useQuery({
    queryKey: ["admin", "sites"],
    queryFn: async (): Promise<AdminSite[]> => {
      const [list, orgList] = await Promise.all([
        api.get<{ sites: AdminSiteWire[]; total: number }>("/api/admin/sites?limit=50"),
        api.get<{ organizations: AdminOrg[]; total: number }>("/api/admin/orgs?limit=200"),
      ]);
      const names = new Map(orgList.data.organizations.map((o) => [o.id, o.name]));
      return list.data.sites.map((site) => ({ ...site, org: names.get(site.org_id) ?? "" }));
    },
    enabled: !forbidden,
  });

  const retryJobs = useMutation({
    mutationFn: async () => {
      const ids = jobs.data?.failedJobs.map((f) => f.id) ?? [];
      await Promise.all(ids.map((id) => api.post<null>(`/api/admin/jobs/${id}/retry`)));
      return { retried: ids.length };
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: ["admin", "jobs"] }),
  });

  if (forbidden) {
    return (
      <div className="mf-set-page">
        <h1 className="mf-set-page__title">Instance</h1>
        <Panel>
          <Empty
            title="This page is for the instance administrator"
            body="Your account can read the sites it has been given, but not the users, storage or job queue of the whole instance. Whoever installed this Micaforge can grant that."
          />
        </Panel>
      </div>
    );
  }

  const storageChannels = (rows: StorageTable[]): Channel[] => {
    const totalRows = rows.reduce((a, r) => a + r.rows, 0);
    const totalBytes = rows.reduce((a, r) => a + r.bytes_on_disk, 0);
    return [
      { key: "tables", label: "Tables", value: String(rows.length) },
      { key: "rows", label: "Rows stored", value: compact(totalRows) },
      { key: "disk", label: "On disk", value: bytes(totalBytes) },
    ];
  };

  const storageColumns: Column<StorageTable>[] = [
    { key: "t", head: "Table", render: (r) => <span className="mf-data">{r.table}</span> },
    { key: "rows", head: "Rows", numeric: true, render: (r) => <span className="mf-data">{num(r.rows)}</span> },
    { key: "b", head: "On disk", numeric: true, render: (r) => <span className="mf-data">{bytes(r.bytes_on_disk)}</span> },
    { key: "parts", head: "Parts", numeric: true, render: (r) => <span className="mf-data">{num(r.parts)}</span> },
    {
      key: "ratio",
      head: "Compression",
      numeric: true,
      render: (r) => <span className="mf-data">{r.compression_ratio == null ? "–" : `${r.compression_ratio}×`}</span>,
    },
  ];

  const jobColumns: Column<Job>[] = [
    { key: "k", head: "Failed job", render: (j) => <span className="mf-data">{j.kind}</span> },
    { key: "a", head: "Attempts", numeric: true, render: (j) => <span className="mf-data">{num(j.attempts)}</span> },
    {
      key: "r",
      head: "Last due",
      numeric: true,
      render: (j) => <span className="mf-data">{ago(j.run_at)}</span>,
    },
  ];

  const userColumns: Column<AdminUser>[] = [
    {
      key: "u",
      head: "Person",
      render: (u) => (
        <span>
          {u.name || "no name"} <span className="mf-data">{u.email}</span>
        </span>
      ),
    },
    {
      key: "o",
      head: "Organisations",
      numeric: true,
      width: "16%",
      render: (u) => <span className="mf-data">{num(u.organizations)}</span>,
    },
    {
      key: "c",
      head: "Joined",
      numeric: true,
      width: "16%",
      render: (u) => <span className="mf-data">{ago(u.created_at)}</span>,
    },
  ];

  const orgColumns: Column<AdminOrg>[] = [
    {
      key: "n",
      head: "Organisation",
      render: (o) => (
        <span>
          {o.name} <span className="mf-data">{o.slug}</span>
        </span>
      ),
    },
    { key: "m", head: "People", numeric: true, width: "14%", render: (o) => <span className="mf-data">{num(o.members)}</span> },
    { key: "s", head: "Sites", numeric: true, width: "14%", render: (o) => <span className="mf-data">{num(o.sites)}</span> },
    { key: "c", head: "Created", numeric: true, width: "16%", render: (o) => <span className="mf-data">{ago(o.created_at)}</span> },
  ];

  const siteColumns: Column<AdminSite>[] = [
    { key: "d", head: "Domain", render: (s) => <span className="mf-data">{s.domain}</span> },
    { key: "n", head: "Number", numeric: true, width: "12%", render: (s) => <span className="mf-data">{s.site_id}</span> },
    { key: "o", head: "Organisation", width: "22%", render: (s) => <span>{s.org}</span> },
    { key: "c", head: "Created", numeric: true, width: "16%", render: (s) => <span className="mf-data">{ago(s.created_at)}</span> },
  ];

  return (
    <div className="mf-set-page">
      <div>
        <h1 className="mf-set-page__title">Instance</h1>
        <p className="mf-set-page__note">
          {overview.data ? (
            <>
              Micaforge <span className="mf-set-admin__version">{overview.data.version}</span>
              {overview.data.self_hosted ? " · self-hosted" : ""}
            </>
          ) : (
            "Everything running on this installation: the people, the data store and the job queue behind it."
          )}
        </p>
      </div>

      <Panel>
        <PanelHead title="What this instance holds" />
        <QueryState query={overview}>
          {(o) => (
            <Readout
              channels={[
                { key: "u", label: "People", value: num(o.counts.users) },
                { key: "o", label: "Organisations", value: num(o.counts.organizations) },
                { key: "s", label: "Sites", value: num(o.counts.sites) },
                {
                  key: "e",
                  label: "Events stored",
                  value: compact(o.events.human + o.events.agent + o.events.bot),
                },
              ]}
            />
          )}
        </QueryState>
      </Panel>

      {/* Feedback is about the instance as a whole, so only the person who
          runs it is shown the list. The server refuses everyone else too. */}
      {user?.instance_admin ? <FeedbackTriage /> : null}

      <Panel>
        <PanelHead
          title="Event store"
          note="ClickHouse, table by table. Retention is applied as a TTL at start, so a table that keeps growing is a table with no TTL set."
        />
        <QueryState query={storage} emptyWhen={(r) => !r.length} empty={<Empty title="No tables reported" body="The server answered, but named no tables. Check that ClickHouse is reachable from the API." />}>
          {(rows) => (
            <>
              <Readout channels={storageChannels(rows)} dense />
              <Sheet rows={rows} columns={storageColumns} getKey={(r) => r.table} />
            </>
          )}
        </QueryState>
      </Panel>

      <Panel>
        <PanelHead
          title="Job queue"
          note="Crawls, imports, report sends and policy re-fetches. A job that has failed is retried on a back-off; one that keeps failing waits here."
        />
        <QueryState query={jobs}>
          {(j) => (
            <>
              <Readout
                dense
                channels={[
                  { key: "p", label: "Waiting", value: num(j.pending) },
                  { key: "r", label: "Running", value: num(j.running) },
                  { key: "f", label: "Failed", value: num(j.failed) },
                  {
                    key: "o",
                    label: "Oldest waiting",
                    value: j.oldest_pending_at ? ago(j.oldest_pending_at) : "–",
                  },
                ]}
              />
              <Sheet
                rows={j.failedJobs}
                columns={jobColumns}
                getKey={(k) => k.id}
                empty={<Empty title="No failed jobs" body="Every job that ran has finished or will retry." />}
              />
              <Foot>
                <Button
                  icon={<IconReplay size={14} />}
                  disabled={!j.failed || retryJobs.isPending}
                  onClick={() => retryJobs.mutate()}
                >
                  Retry every failed job
                </Button>
                <span className="mf-set-foot__spacer" />
                <Result action={retryJobs} done="Failed jobs queued again." working="Queueing…" />
              </Foot>
            </>
          )}
        </QueryState>
      </Panel>

      <Panel>
        <PanelHead
          title="People"
          note="Everyone with an account on this instance."
          actions={
            <TextInput
              aria-label="Search people by name or address"
              placeholder="Search"
              value={userQ}
              onChange={(e) => setUserQ(e.target.value)}
            />
          }
        />
        <QueryState query={users}>
          {(rows) => (
            <>
              <Sheet
                rows={rows}
                columns={userColumns}
                getKey={(u) => u.id}
                empty={
                  <Empty
                    title={q ? "Nobody matches that" : "No accounts yet"}
                    body={q ? "Try part of an address instead." : "The first account created becomes the instance administrator."}
                  />
                }
              />
              {users.isError ? (
                <Foot tight>
                  <span className="mf-set-foot__say" data-tone="warn" role="alert">
                    {errText(users.error)}
                  </span>
                </Foot>
              ) : null}
            </>
          )}
        </QueryState>
      </Panel>

      <Panel>
        <PanelHead title="Organisations" />
        <QueryState query={orgs}>
          {(rows) => (
            <Sheet
              rows={rows}
              columns={orgColumns}
              getKey={(o) => o.id}
              empty={<Empty title="No organisation yet" body="One is created with the first account." />}
            />
          )}
        </QueryState>
      </Panel>

      <Panel>
        <PanelHead title="Sites" note="Site numbers are issued in order and never reused, including after a delete." />
        <QueryState query={sites}>
          {(rows) => (
            <>
              <Sheet
                rows={rows}
                columns={siteColumns}
                getKey={(s) => s.id}
                empty={<Empty title="No site is being recorded" body="A site appears here the moment anyone adds one." />}
              />
              <Foot tight>
                <Note>The first fifty by creation date. Use the stats API for the whole list.</Note>
              </Foot>
            </>
          )}
        </QueryState>
      </Panel>
    </div>
  );
}

export default AdminScreen;
