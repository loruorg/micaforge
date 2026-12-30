-- Micaforge: the one help email of the hosted service, and who does not want it.
--
-- No row means never sent and not refused. Codes, receipts, invitations, alerts
-- and usage emails do not look here: they are part of the service.
CREATE TABLE IF NOT EXISTS help_mail (
    user_id          uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    unsubscribed_at  timestamptz,
    -- When the email about an account without data was sent. Once per person.
    setup_sent_at    timestamptz
);
