-- 46Hz schema v25 — what the external AI used, month by month (embedded
-- SQLite engine).
--
-- `ai_usage_months` has one row per calendar month (UTC, `YYYY-MM`: the month
-- providers bill): how many calls went to the external provider, the tokens it
-- counted, and what they cost at the prices of the settings when each call was
-- made, in millionths of a US dollar. The monthly budget
-- (`aiMonthlyBudgetUsd`) is measured against it. Numbers only: nothing says
-- who caused a call or what it was about.

CREATE TABLE ai_usage_months (
    month TEXT NOT NULL PRIMARY KEY,
    calls INTEGER NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cost_micro_usd INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
