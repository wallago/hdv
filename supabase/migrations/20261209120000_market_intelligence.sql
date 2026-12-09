-- Add a short-term trend to the existing one-shot sniffer's market analysis.
-- This deliberately uses only prices already collected by the passive sniffer;
-- it does not automate the Dofus client or introduce a background service.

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
    stddev_samp(price) / nullif(avg(price), 0) as average_spread,
    avg(price) filter (where day > current_date - 7) as recent_average,
    avg(price) filter (
      where day > current_date - 14 and day <= current_date - 7
    ) as previous_average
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
  round(
    (history.recent_average - history.previous_average)
      / nullif(history.previous_average, 0),
    4
  ) as trend
from offers as offer
join latest_averages as average using (item_id)
left join history using (item_id);

revoke all on public.deals from anon;
grant select on public.deals to authenticated;
