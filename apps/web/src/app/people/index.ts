/**
 * PEOPLE: sessions, visitors, replay.
 *
 * The barrel the router mounts. `SessionsScreen.tsx` additionally holds this
 * area's shared floor (the site-timezone formatters, the pager and the
 * envelope helper), `types.ts` the response shapes, and `VisitorDetail.tsx`
 * holds the erasure dialog the replay screens reuse, so both are re-exported
 * here rather than reached for through a deep import.
 */
import "../../styles/app/people.css";

export { SessionsScreen } from "./SessionsScreen";
export { SessionDetail } from "./SessionDetail";
export { VisitorsScreen } from "./VisitorsScreen";
export { VisitorDetail } from "./VisitorDetail";
export { ReplayScreen } from "./ReplayScreen";
export { ReplayPlayer, ReplayStage } from "./ReplayPlayer";

export { Pager, Subject, useBase, useEnvelope, statsKey } from "./SessionsScreen";
export { ErasureDialog, IconErase } from "./VisitorDetail";

export type { ReplayEvent, ReplayRow, SessionHit, SessionRow, VisitorRow } from "./types";
export type { ErasureLine } from "./VisitorDetail";
