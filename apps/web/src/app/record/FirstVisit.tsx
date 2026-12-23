/** A site with nothing recorded yet: the one tag to add, and what will show. */
import { useMemo } from "react";

import { publicOrigin } from "../../lib/api";
import { demoRecord } from "../../lib/demo";
import { Button, CopyField, Panel, PanelHead } from "../../components/react/ui";
import { TimeChart } from "../../components/react/TimeChart";

export function FirstVisit({
  domain,
  siteId,
  period,
  onRecheck,
}: {
  domain?: string;
  siteId: number | undefined;
  period: string;
  onRecheck: () => void;
}) {
  const demo = useMemo(() => demoRecord(30, 20260821, Date.now()), []);
  return (
    <Panel>
      <PanelHead
        title="Waiting for the first visit"
        note={`${period}: no data for ${domain ?? "this site"}. Add the tag and data starts with the next pageview.`}
        actions={
          <Button size="sm" onClick={onRecheck}>
            Check again
          </Button>
        }
      />
      <div className="mfr-install">
        <div className="mfr-install__say">
          <p className="mfr-install__body">
            One tag, no cookie, no consent banner. AI crawlers do not run scripts, so they are counted on your server
            instead.
          </p>
          <CopyField
            label="Paste this before </head>"
            value={`<script defer src="${publicOrigin()}/mf.js" data-site="${siteId ?? ""}"></script>`}
          />
        </div>
        <div className="mfr-install__demo">
          <TimeChart
            demo
            height={240}
            layout="rows"
            times={demo.times}
            timeZone="UTC"
            series={[
              { id: "people", label: "People", color: "var(--mf-people)", values: demo.readers },
              { id: "ai", label: "AI crawler fetches", color: "var(--mf-ai)", shape: "step", values: demo.machines },
            ]}
          />
        </div>
      </div>
    </Panel>
  );
}
