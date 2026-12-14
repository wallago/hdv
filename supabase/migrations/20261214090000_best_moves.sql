-- Best moves: what to buy with a budget, ranked by realistic profit.
--
-- The game's price chart (opened by clicking an item in the HDV) counts the
-- units sold each day across the whole HDV. The sniffer now uploads that
-- count with each day's average, so demand is observed, not guessed from
-- listings. `market` sums up each item; `moves(budget, …)` sizes and ranks
-- what to buy.

-- ── Units sold per day ──────────────────────────────────────────────────────

-- Units sold that day in the whole HDV, from the game's chart; null for days
-- stored before the sniffer read it.
alter table public.averages add column if not exists sold bigint;

-- Stores one batch from the sniffer:
--   {
--     "lots": [{"at": 1765120000000, "item": 16487, "kind": 38, "prices": [999, 11662, 0, 0]}],
--     "averages": [{"at": 1765120000000, "items": [[16487, 1222], …]}],
--     "days": [{"item": 16211, "day": 1765195200000, "price": 9898, "sold": 194}]
--   }
-- `at` is when the sniffer saw it and `day` noon UTC of a chart's day, both
-- in milliseconds since the Unix epoch. A price of 0 means none on sale.
-- Averages and days keep the latest value seen for each day.
create or replace function public.ingest(batch jsonb)
returns void
language sql
security invoker
set search_path = ''
as $$
  insert into public.lots (seen_at, item_id, item_type, x1, x10, x100, x1000)
  select
    to_timestamp((lot ->> 'at')::bigint / 1000.0),
    (lot ->> 'item')::integer,
    (lot ->> 'kind')::integer,
    nullif((lot -> 'prices' ->> 0)::bigint, 0),
    nullif((lot -> 'prices' ->> 1)::bigint, 0),
    nullif((lot -> 'prices' ->> 2)::bigint, 0),
    nullif((lot -> 'prices' ->> 3)::bigint, 0)
  from jsonb_array_elements(coalesce(batch -> 'lots', '[]')) as lot;

  insert into public.averages (item_id, day, price, seen_at)
  select distinct on (item_id, day) item_id, day, price, seen_at
  from (
    select
      (entry ->> 0)::integer as item_id,
      (to_timestamp((tab ->> 'at')::bigint / 1000.0) at time zone 'Europe/Paris')::date as day,
      (entry ->> 1)::bigint as price,
      to_timestamp((tab ->> 'at')::bigint / 1000.0) as seen_at
    from jsonb_array_elements(coalesce(batch -> 'averages', '[]')) as tab,
      jsonb_array_elements(tab -> 'items') as entry
  ) as rows
  order by item_id, day, seen_at desc
  on conflict (item_id, day) do update
  set price = excluded.price, seen_at = excluded.seen_at
  where excluded.seen_at >= averages.seen_at;

  insert into public.averages (item_id, day, price, sold, seen_at)
  select distinct on (item_id, day) item_id, day, price, sold, now()
  from (
    select
      (entry ->> 'item')::integer as item_id,
      (to_timestamp((entry ->> 'day')::bigint / 1000.0) at time zone 'Europe/Paris')::date
        as day,
      (entry ->> 'price')::bigint as price,
      (entry ->> 'sold')::bigint as sold
    from jsonb_array_elements(coalesce(batch -> 'days', '[]')) as entry
  ) as rows
  order by item_id, day
  on conflict (item_id, day) do update
  set price = excluded.price, sold = excluded.sold, seen_at = excluded.seen_at;
$$;

revoke all on function public.ingest(jsonb) from public, anon, authenticated;
grant execute on function public.ingest(jsonb) to service_role;

-- ── Market ──────────────────────────────────────────────────────────────────

-- One row per item seen on sale in the last three days:
--   `x1` … `x1000`   the cheapest lot of each size, when last seen;
--   `sell_price`     what a unit should resell for: the last week's average,
--                    weighted by units sold, cut by a week of fall when the
--                    price is falling (a rise is not counted on);
--   `sold_per_day`   units the whole HDV sold per day over the last week,
--                    from the game's chart (null: chart never opened since
--                    the sniffer reads it);
--   `volatility`     standard deviation over mean of the daily average, two
--                    weeks;
--   `confidence`     0 to 1, how much the numbers can be trusted: how fresh
--                    the lot prices are, days of history, days of sales.
create view public.market
with (security_invoker = true)
as
with latest as (
  select distinct on (item_id) item_id, item_type, seen_at, x1, x10, x100, x1000
  from public.lots
  where seen_at > now() - interval '3 days'
  order by item_id, seen_at desc
),
week as (
  select
    item_id,
    count(sold)::integer as sales_days,
    avg(sold) as sold_per_day,
    sum(price * sold) filter (where sold is not null)::numeric / nullif(sum(sold), 0)
      as sold_price,
    avg(price) as mean_price
  from public.averages
  where day > current_date - 8
  group by item_id
),
fortnight as (
  select
    item_id,
    count(*)::integer as days,
    stddev_samp(price) / nullif(avg(price), 0) as volatility,
    (regr_slope(price, day - current_date))::numeric / nullif(avg(price), 0) * 7
      as week_change
  from public.averages
  where day > current_date - 14
  group by item_id
),
last_average as (
  select distinct on (item_id) item_id, price
  from public.averages
  order by item_id, day desc
),
month as (
  select item_id, array_agg(price order by day) as history
  from public.averages
  where day > current_date - 30
  group by item_id
),
joined as (
  select
    latest.*,
    coalesce(week.sold_price, week.mean_price, last_average.price)
      * (1 + least(0, coalesce(fortnight.week_change, 0))) as sell_price,
    week.sold_per_day,
    coalesce(week.sales_days, 0) as sales_days,
    coalesce(fortnight.days, 0) as history_days,
    fortnight.volatility,
    fortnight.week_change,
    month.history,
    extract(epoch from now() - latest.seen_at) / 3600 as age_hours
  from latest
  join last_average using (item_id)
  left join week using (item_id)
  left join fortnight using (item_id)
  left join month using (item_id)
)
select
  item_id,
  item_type,
  seen_at,
  x1,
  x10,
  x100,
  x1000,
  round(sell_price, 1) as sell_price,
  round(sold_per_day, 1) as sold_per_day,
  sales_days,
  history_days,
  round(volatility, 4) as volatility,
  round(week_change, 4) as week_change,
  history,
  round(
    (case
      when age_hours < 1 then 1
      when age_hours < 6 then 0.8
      when age_hours < 24 then 0.6
      else 0.3
    end
    * (0.4 + 0.6 * least(history_days, 7) / 7.0)
    * case when sales_days >= 3 then 1 when sales_days > 0 then 0.8 else 0.5 end)::numeric,
    2
  ) as confidence
from joined
where sell_price > 0;

revoke all on public.market from anon;
grant select on public.market to authenticated;

-- ── Moves ───────────────────────────────────────────────────────────────────

-- Every profitable item `budget` can buy, ranked, best first. Each comes with
-- the lot size to buy, how many lots, and what reselling them should bring.
--
--   `strategy`   `fast` (default) ranks by profit per day the kamas are
--                tied up, `balanced` leans less on speed, `max` ranks by
--                profit alone;
--   `max_hours`  how long you are ready to wait for it all to sell.
--
-- Assumptions, to read the numbers by:
--   * you sell at the week's average and pay the HDV's 2% listing tax;
--   * you get a fifth of the item's daily sales (`SHARE`): other sellers
--     compete for the same buyers. The number of lots is capped to what
--     that share sells within `max_hours`;
--   * only the cheapest lot of each size is known: the next ones may cost
--     more. `max_unit_price` is the most to pay per unit and still keep a
--     5% margin: stop buying once lots cost more;
--   * an item with no sales count yet (`liquidity` unknown) gets one lot and
--     is assumed to sell three times slower than `max_hours`.
create function public.moves(
  budget bigint,
  strategy text default 'fast',
  max_hours numeric default 24
)
returns table (
  item_id integer,
  item_type integer,
  seen_at timestamptz,
  lot_size integer,
  lot_price bigint,
  unit_price numeric,
  max_unit_price bigint,
  sell_price numeric,
  unit_profit numeric,
  roi numeric,
  lots integer,
  quantity integer,
  invest bigint,
  profit bigint,
  sold_per_day numeric,
  sales_days integer,
  sell_hours numeric,
  liquidity text,
  volatility numeric,
  risk text,
  confidence numeric,
  history bigint[],
  score numeric,
  fits boolean
)
language sql
stable
security invoker
set search_path = ''
as $$
  with params as (
    select 0.02 as tax, 0.2 as share, greatest(max_hours, 1) as hours
  ),
  offers as (
    select
      market.*,
      size.lot_size,
      size.lot_price,
      size.lot_price::numeric / size.lot_size as unit_price
    from public.market
    cross join lateral (
      values (1, market.x1), (10, market.x10), (100, market.x100), (1000, market.x1000)
    ) as size (lot_size, lot_price)
    where size.lot_price is not null and size.lot_price <= budget
  ),
  sized as (
    select
      offers.*,
      offers.sell_price * (1 - params.tax) - offers.unit_price as unit_profit,
      greatest(
        1,
        least(
          floor(budget::numeric / offers.lot_price),
          coalesce(
            floor(offers.sold_per_day * params.share * params.hours / 24 / offers.lot_size),
            1
          )
        )
      )::integer as lots,
      params.share,
      params.hours,
      params.tax
    from offers, params
  ),
  timed as (
    select
      sized.*,
      sized.lots * sized.lot_size as quantity,
      case
        when sized.sold_per_day > 0
          then sized.lots * sized.lot_size / (sized.sold_per_day * sized.share) * 24
      end as sell_hours
    from sized
    where sized.unit_profit > 0
  ),
  scored as (
    select
      timed.*,
      round(timed.unit_profit * timed.quantity) as profit,
      greatest(coalesce(timed.sell_hours, timed.hours * 3), 1) / 24 as days
    from timed
  ),
  ranked as (
    select
      scored.*,
      scored.profit
        * case strategy
            when 'max' then 1
            when 'balanced' then 1 / sqrt(scored.days)
            else 1 / scored.days
          end
        * scored.confidence
        / (1 + 2 * coalesce(scored.volatility, 0.3)) as score
    from scored
  )
  select best.*
  from (
    select distinct on (ranked.item_id)
      ranked.item_id,
      ranked.item_type,
      ranked.seen_at,
      ranked.lot_size,
      ranked.lot_price,
      round(ranked.unit_price, 1),
      floor(ranked.sell_price * (1 - ranked.tax) / 1.05)::bigint,
      ranked.sell_price,
      round(ranked.unit_profit, 1),
      round(ranked.unit_profit / ranked.unit_price, 4),
      ranked.lots,
      ranked.quantity,
      (ranked.lots * ranked.lot_price)::bigint,
      ranked.profit::bigint,
      ranked.sold_per_day,
      ranked.sales_days,
      round(ranked.sell_hours, 1),
      case
        when ranked.sold_per_day is null then 'unknown'
        when ranked.sold_per_day >= 1000 then 'very high'
        when ranked.sold_per_day >= 200 then 'high'
        when ranked.sold_per_day >= 30 then 'medium'
        else 'low'
      end,
      ranked.volatility,
      case
        when ranked.volatility is null then 'unknown'
        when ranked.volatility < 0.05 then 'stable'
        when ranked.volatility < 0.15 then 'moderate'
        when ranked.volatility < 0.3 then 'volatile'
        else 'extreme'
      end,
      ranked.confidence,
      ranked.history,
      round(ranked.score, 2) as score,
      coalesce(ranked.sell_hours <= ranked.hours, false)
    from ranked
    order by ranked.item_id, ranked.score desc
  ) as best
  order by best.score desc
$$;

revoke all on function public.moves(bigint, text, numeric) from public, anon;
grant execute on function public.moves(bigint, text, numeric) to authenticated;
