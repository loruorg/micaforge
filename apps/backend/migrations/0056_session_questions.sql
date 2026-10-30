-- Micaforge: questions asked of many sessions at once.
--
-- A person asks one question ("why did visitors leave /pricing?") of the
-- sessions in a window. The model reads each session, answers it for that
-- session, and groups the answers into themes; the server counts them. The
-- work takes a minute or more, so the question is a row the dashboard polls
-- while it runs and reopens later, with the answer as it was read: the
-- sessions behind it may have expired since.
--
-- Like `ai_conversations`, a question belongs to one person on one site, and
-- deleting either takes it with it.

CREATE TABLE IF NOT EXISTS ai_session_questions (
    id          uuid PRIMARY KEY,
    site_id     uuid NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    question    text NOT NULL,
    -- What was read: the window, the timezone, the filters and whether only
    -- recorded sessions were. Stored as asked, so the answer can say which
    -- sessions it is about.
    scope       jsonb NOT NULL,
    status      text NOT NULL DEFAULT 'running'
                CHECK (status IN ('running', 'done', 'failed')),
    -- Sessions in scope, before the cap on how many one question reads.
    matched     bigint NOT NULL DEFAULT 0,
    -- Sessions this question will read, and how many it has read so far.
    total       integer NOT NULL DEFAULT 0,
    read        integer NOT NULL DEFAULT 0,
    -- The themes, their counts and each session's answer. Present exactly
    -- when the question is done.
    result      jsonb,
    -- Why it failed. Present exactly when it failed.
    error       text,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((status = 'done') = (result IS NOT NULL)),
    CHECK ((status = 'failed') = (error IS NOT NULL))
);

-- `session_questions::list` reads one person's questions on one site, newest
-- first.
CREATE INDEX IF NOT EXISTS ai_session_questions_owner_idx
    ON ai_session_questions (user_id, site_id, created_at DESC);
