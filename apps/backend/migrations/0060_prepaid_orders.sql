-- Micaforge: a plan paid for in advance, with crypto.
--
-- A crypto payment cannot renew by itself, so it buys one period: a month or a
-- year. That is an order with a start and an end, not a subscription, and it
-- stays out of `org_billing`, whose row every Stripe event overwrites.
--
-- `amount` and `currency` are the price on the day of the order. The webhook
-- must name the same ones before the order counts as paid.
CREATE TABLE IF NOT EXISTS prepaid_orders (
    id                uuid PRIMARY KEY,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    plan_id           text NOT NULL,
    billing_interval  text NOT NULL CHECK (billing_interval IN ('month', 'year')),
    -- Minor units (cents).
    amount            bigint NOT NULL CHECK (amount > 0),
    currency          text NOT NULL,
    -- The payment gateway's invoice, once it exists.
    invoice_id        text,
    status            text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'paid', 'refunded')),
    -- The time that was paid for. Set together, when the payment is final.
    period_start      timestamptz,
    period_end        timestamptz,
    -- When the email about the end of this period was sent.
    reminded_at       timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    CHECK ((period_start IS NULL) = (period_end IS NULL)),
    CHECK (status <> 'paid' OR period_end IS NOT NULL)
);

CREATE INDEX IF NOT EXISTS prepaid_orders_paid_idx
    ON prepaid_orders (org_id, period_end) WHERE status = 'paid';
