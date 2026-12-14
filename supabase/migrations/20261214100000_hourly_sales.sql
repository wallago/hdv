-- Hourly sales: the price chart also lists the units sold in each hour of
-- about the last day. `market.sold_per_day` now leans on them when they are
-- fresh, so a move's selling time follows today's demand, not only last
-- week's.

-- ── Hourly sales ────────────────────────────────────────────────────────────

-- Units sold per hour in the whole HDV, and their average price; two weeks
-- kept. `seen_at` is when the chart was read.
create table public.sales_hourly (
  item_id integer not null,
  hour timestamptz not null,
  price bigint not null,
  sold bigint not null,
  seen_at timestamptz not null,
  primary key (item_id, hour)
);
create index sales_hourly_item_seen_at on public.sales_hourly (item_id, seen_at desc);

alter table public.sales_hourly enable row level security;
revoke all on public.sales_hourly from anon;
revoke insert, update, delete, truncate on public.sales_hourly from authenticated;
create policy "owners read hourly sales" on public.sales_hourly
for select to authenticated using ((select private.is_owner()));

-- ── Ingest ──────────────────────────────────────────────────────────────────

-- Same as before, plus:
--   "hours": [{"item": 16211, "hour": 1765206000000, "price": 9983, "sold": 7}]
-- `hour` is the start of the hour, in milliseconds since the Unix epoch.
-- Hours older than two weeks are dropped as new ones come in.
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

  insert into public.sales_hourly (item_id, hour, price, sold, seen_at)
  select distinct on (item_id, hour) item_id, hour, price, sold, now()
  from (
    select
      (entry ->> 'item')::integer as item_id,
      to_timestamp((entry ->> 'hour')::bigint / 1000.0) as hour,
      (entry ->> 'price')::bigint as price,
      (entry ->> 'sold')::bigint as sold
    from jsonb_array_elements(coalesce(batch -> 'hours', '[]')) as entry
  ) as rows
  order by item_id, hour
  on conflict (item_id, hour) do update
  set price = excluded.price, sold = excluded.sold, seen_at = excluded.seen_at;

  delete from public.sales_hourly where hour < now() - interval '14 days';
$$;

revoke all on function public.ingest(jsonb) from public, anon, authenticated;
grant execute on function public.ingest(jsonb) to service_role;

-- ── Market ──────────────────────────────────────────────────────────────────

-- Same columns as before, with two changes:
--   `sold_per_day`  when the chart was read in the last two days, the mean of
--                   the week's daily rate and the day before that reading
--                   (hours with no sales count as zero); else the week's rate;
--   `sold_24h`      (new, last) units sold in the 24 hours before the chart
--                   was last read, null when not read in two days.
create or replace view public.market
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
read_at as (
  select item_id, max(seen_at) as seen_at
  from public.sales_hourly
  group by item_id
  having max(seen_at) > now() - interval '2 days'
),
recent as (
  select read_at.item_id, coalesce(sum(hourly.sold), 0) as sold_24h
  from read_at
  left join public.sales_hourly as hourly
    on hourly.item_id = read_at.item_id
    and hourly.hour > read_at.seen_at - interval '24 hours'
  group by read_at.item_id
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
    case
      when recent.sold_24h is not null and week.sold_per_day is not null
        then (recent.sold_24h + week.sold_per_day) / 2
      else coalesce(recent.sold_24h, week.sold_per_day)
    end as sold_per_day,
    coalesce(week.sales_days, 0) as sales_days,
    coalesce(fortnight.days, 0) as history_days,
    fortnight.volatility,
    fortnight.week_change,
    month.history,
    recent.sold_24h,
    extract(epoch from now() - latest.seen_at) / 3600 as age_hours
  from latest
  join last_average using (item_id)
  left join week using (item_id)
  left join recent using (item_id)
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
  ) as confidence,
  sold_24h
from joined
where sell_price > 0;

revoke all on public.market from anon;
grant select on public.market to authenticated;
