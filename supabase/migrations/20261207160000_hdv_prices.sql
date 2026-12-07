-- HDV prices sent by the sniffer, and the deals worked out from them.
--
-- The sniffer writes through `ingest`, with the secret key, from the PC only.
-- The web app reads `deals` with the publishable key, signed in: every table
-- is closed to everyone but the accounts listed in `private.owners`.

create schema if not exists private;

-- ── Owners ──────────────────────────────────────────────────────────────────

-- Accounts allowed to read prices. Add yours once, after signing up:
--   insert into private.owners (user_id)
--   select id from auth.users where email = '<your email>';
create table private.owners (
  user_id uuid primary key references auth.users (id) on delete cascade
);

-- Whether the signed-in account is an owner.
create function private.is_owner()
returns boolean
language sql
stable
security definer
set search_path = ''
as $$
  select exists (
    select 1 from private.owners where user_id = (select auth.uid())
  )
$$;

revoke all on function private.is_owner() from public, anon;
grant usage on schema private to authenticated;
grant execute on function private.is_owner() to authenticated;

-- ── Raw data ────────────────────────────────────────────────────────────────

-- Cheapest price per lot size, each time an item is opened in the HDV.
-- A null price means no lot of that size was on sale.
create table public.lots (
  id bigint generated always as identity primary key,
  seen_at timestamptz not null,
  item_id integer not null,
  item_type integer,
  x1 bigint,
  x10 bigint,
  x100 bigint,
  x1000 bigint
);
create index lots_item_seen_at on public.lots (item_id, seen_at desc);
create index lots_seen_at on public.lots (seen_at);

-- Lots older than two weeks, folded to the cheapest price seen each day.
create table public.lots_daily (
  day date not null,
  item_id integer not null,
  item_type integer,
  x1 bigint,
  x10 bigint,
  x100 bigint,
  x1000 bigint,
  samples integer not null,
  primary key (item_id, day)
);

-- The game's average price per unit, one row per item per day (Paris time).
create table public.averages (
  item_id integer not null,
  day date not null,
  price bigint not null,
  seen_at timestamptz not null,
  primary key (item_id, day)
);

-- ── Access ──────────────────────────────────────────────────────────────────

alter table public.lots enable row level security;
alter table public.lots_daily enable row level security;
alter table public.averages enable row level security;

revoke all on public.lots, public.lots_daily, public.averages from anon;
revoke insert, update, delete, truncate on public.lots, public.lots_daily, public.averages
from authenticated;

create policy "owners read lots" on public.lots
for select to authenticated using ((select private.is_owner()));
create policy "owners read daily lots" on public.lots_daily
for select to authenticated using ((select private.is_owner()));
create policy "owners read averages" on public.averages
for select to authenticated using ((select private.is_owner()));

-- ── Ingest ──────────────────────────────────────────────────────────────────

-- Stores one batch from the sniffer:
--   {
--     "lots": [{"at": 1765120000000, "item": 16487, "kind": 38, "prices": [999, 11662, 0, 0]}],
--     "averages": [{"at": 1765120000000, "items": [[16487, 1222], …]}]
--   }
-- `at` is when the sniffer saw it, in milliseconds since the Unix epoch. A
-- price of 0 means none on sale. Averages keep the latest value of each day.
create function public.ingest(batch jsonb)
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
$$;

revoke all on function public.ingest(jsonb) from public, anon, authenticated;
grant execute on function public.ingest(jsonb) to service_role;

-- ── Deals ───────────────────────────────────────────────────────────────────

-- Every lot on sale in the last three days, against the item's latest
-- average. `profit` is what reselling the lot unit by unit at the average
-- would bring, after the 2% tax paid when listing in the HDV.
-- `average_spread` is how much the average moved over two weeks (standard
-- deviation over mean): low means a steady price.
create view public.deals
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
  round(history.average_spread, 4) as average_spread
from offers as offer
join latest_averages as average using (item_id)
left join history using (item_id);

revoke all on public.deals from anon;
grant select on public.deals to authenticated;

-- ── Retention ───────────────────────────────────────────────────────────────

-- Folds lots older than two weeks into `lots_daily`, and drops averages older
-- than 90 days. Runs every night.
create function private.compact()
returns void
language sql
security definer
set search_path = ''
as $$
  with old as (
    delete from public.lots
    where seen_at < now() - interval '14 days'
    returning *
  )
  insert into public.lots_daily (day, item_id, item_type, x1, x10, x100, x1000, samples)
  select
    (seen_at at time zone 'Europe/Paris')::date,
    item_id,
    max(item_type),
    min(x1),
    min(x10),
    min(x100),
    min(x1000),
    count(*)::integer
  from old
  group by 1, 2
  on conflict (item_id, day) do update
  set
    x1 = least(lots_daily.x1, excluded.x1),
    x10 = least(lots_daily.x10, excluded.x10),
    x100 = least(lots_daily.x100, excluded.x100),
    x1000 = least(lots_daily.x1000, excluded.x1000),
    samples = lots_daily.samples + excluded.samples;

  delete from public.averages where day < current_date - 90;
$$;

revoke all on function private.compact() from public, anon, authenticated;

create extension if not exists pg_cron;
select cron.schedule('hdv-compact', '17 3 * * *', 'select private.compact()');
