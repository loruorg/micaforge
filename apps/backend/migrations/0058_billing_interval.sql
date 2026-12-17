-- Micaforge: a paid plan is billed by the month or by the year.
--
-- Which of the plan's two Stripe prices the subscription is on, as the webhook
-- last read it. NULL with no subscription.
ALTER TABLE org_billing
    ADD COLUMN IF NOT EXISTS billing_interval text CHECK (billing_interval IN ('month', 'year'));
