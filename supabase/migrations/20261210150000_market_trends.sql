-- Market trends: where each item's average price is heading, from the daily
-- averages the sniffer stores (`public.averages`, 90 days kept). The `deals`
-- view gains the same columns, so a deal on a falling item shows as one.

-- ── Trends ──────────────────────────────────────────────────────────────────

-- One row per item with an average in the last 30 days:
--   `week_change`   the 14-day fitted slope, as a share of the price per week
--                   (0.08 = rising 8% a week);
--   `month_change`  the latest average against the 30-day mean;
--   `volatility`    standard deviation over mean, over 30 days;
--   `history`       the daily averages of those 30 days, oldest first;
--   `trend`         `new` under 5 days of history, else `volatile`, `rising`,
--                   `falling` or `flat`.
create view public.trends
with (security_invoker = true)
as
with month as (
  select item_id, day, price
  from public.averages
  where day > current_date - 30
),
stats as (
  select
    item_id,
    count(*)::integer as days,
    max(day) as latest_day,
    avg(price) as month_mean,
    stddev_samp(price) / nullif(avg(price), 0) as volatility,
    (regr_slope(price, day - current_date) filter (where day > current_date - 14))::numeric
      / nullif(avg(price) filter (where day > current_date - 14), 0) * 7 as week_change,
    array_agg(price order by day) as history
  from month
  group by item_id
),
latest as (
  select distinct on (item_id) item_id, price
  from month
  order by item_id, day desc
)
select
  stats.item_id,
  latest.price as average_price,
  stats.latest_day,
  stats.days,
  round(stats.week_change, 4) as week_change,
  round(latest.price / nullif(stats.month_mean, 0) - 1, 4) as month_change,
  round(stats.volatility, 4) as volatility,
  case
    when stats.days < 5 or stats.week_change is null then 'new'
    when stats.volatility > 0.15 then 'volatile'
    when stats.week_change > 0.03 then 'rising'
    when stats.week_change < -0.03 then 'falling'
    else 'flat'
  end as trend,
  stats.history
from stats
join latest using (item_id);

revoke all on public.trends from anon;
grant select on public.trends to authenticated;

-- ── Deals, with their trend ─────────────────────────────────────────────────

-- Same as before, plus the item's trend columns at the end.
create or replace view public.deals
with (security_invoker = true)
as
with latest_lots as (
  select distinct on (item_id) *
  from public.lots
  where seen_at > now() - interval '3 days'
  order by item_id, seen_at desc
),
offers as (
  select lot.item_id, lot.item_type, lot.seen_at, size.lot_size, size.lot_price
  from latest_lots as lot
  cross join lateral (
    values (1, lot.x1), (10, lot.x10), (100, lot.x100), (1000, lot.x1000)
  ) as size (lot_size, lot_price)
  where size.lot_price is not null
),
latest_averages as (
  select distinct on (item_id) item_id, price
  from public.averages
  order by item_id, day desc
),
history as (
  select
    item_id,
    count(*)::integer as average_days,
    stddev_samp(price) / nullif(avg(price), 0) as average_spread
  from public.averages
  where day > current_date - 14
  group by item_id
)
select
  offer.item_id,
  offer.item_type,
  offer.seen_at,
  offer.lot_size,
  offer.lot_price,
  round(offer.lot_price::numeric / offer.lot_size, 1) as unit_price,
  average.price as average_price,
  round(average.price * offer.lot_size * 0.98 - offer.lot_price)::bigint as profit,
  round((average.price * offer.lot_size * 0.98 - offer.lot_price) / offer.lot_price, 4)
    as margin,
  history.average_days,
  round(history.average_spread, 4) as average_spread,
  trend.trend,
  trend.week_change,
  trend.month_change,
  trend.volatility,
  trend.history
from offers as offer
join latest_averages as average using (item_id)
left join history using (item_id)
left join public.trends as trend using (item_id);
