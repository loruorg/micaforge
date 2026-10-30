-- Micaforge: the per-site session replay switch.
--
-- One row per site whose owner has touched the replay settings. No row means
-- replay is off, which is the default for every site: a recorder is the part
-- of the product most able to keep something nobody meant to keep, so it is
-- turned on by a person, for one site, on purpose.
--
-- The ingest path reads this table (through a cache of a few seconds), and
-- refuses every frame for a site whose row says off, so switching it off stops
-- the recording even on pages whose script tag still asks for it.
--
-- `sample_rate` is the percent of visitors recorded, decided on the server per
-- visitor and day from the visitor digest, so every page a visitor opens today
-- agrees. `mask_text` replaces every character of the page's text with `*` in
-- the browser, before a frame is built. Neither is a promise about data
-- already stored: changing them changes what is recorded next.

CREATE TABLE IF NOT EXISTS site_replay (
    site_id      uuid PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE,
    enabled      boolean NOT NULL DEFAULT false,
    sample_rate  smallint NOT NULL DEFAULT 100 CHECK (sample_rate BETWEEN 1 AND 100),
    mask_text    boolean NOT NULL DEFAULT false,
    -- Who changed it last, while that account exists.
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at   timestamptz NOT NULL DEFAULT now()
);
