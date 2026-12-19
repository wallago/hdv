-- The existing sniffer stores a single market. Enable only on Draconiros.
create table public.price_checks (
  server_id integer not null default 3 check (server_id = 3),
  item_id integer not null check (item_id > 0),
  lot_size integer not null check (lot_size in (1, 10, 100, 1000)),
  source text not null check (source in ('astrub', 'manual')),
  price bigint check (price > 0),
  recorded_at timestamptz,
  checked_at timestamptz not null default now(),
  primary key (server_id, item_id, lot_size, source)
);
alter table public.price_checks enable row level security;
revoke all on public.price_checks from public, anon, authenticated;
grant select on public.price_checks to authenticated;
grant select, insert, update on public.price_checks to service_role;
create policy "owners read checks" on public.price_checks for select
to authenticated using ((select private.is_owner()));

create table public.price_requests (
  item_id integer primary key check (item_id > 0),
  requested_at timestamptz not null default now()
);
alter table public.price_requests enable row level security;
revoke all on public.price_requests from public, anon, authenticated;
grant insert (item_id), select on public.price_requests to authenticated;
grant select, delete on public.price_requests to service_role;
create policy "owners request checks" on public.price_requests for insert
to authenticated with check ((select private.is_owner()));
create policy "owners see requests" on public.price_requests for select
to authenticated using ((select private.is_owner()));

-- Pick a recently scanned item only when there is no explicit phone request.
-- Do not automatically revisit an item until there is another scan.
create function public.next_price_check()
returns table (item_id integer)
language sql stable security invoker set search_path = ''
as $$
  select l.item_id from public.lots l
  where l.seen_at between now() - interval '30 minutes' and now()
    and not exists (
      select 1 from public.price_checks c
      where c.server_id = 3 and c.item_id = l.item_id and c.source = 'astrub'
        and (c.checked_at >= l.seen_at or c.checked_at > now() - interval '15 minutes')
    )
  order by l.seen_at desc limit 1
$$;
revoke all on function public.next_price_check() from public, anon, authenticated;
grant execute on function public.next_price_check() to service_role;

-- Include ingredients and outputs even when they are not resale candidates.
create function public.latest_lots(ids integer[])
returns table (item_id integer, seen_at timestamptz, lot_size integer, price bigint)
language sql stable security invoker set search_path = ''
as $$
  select i.id, l.seen_at, p.size, p.price
  from unnest(ids[1:20]) i(id)
  cross join lateral (
    select * from public.lots where lots.item_id = i.id
    order by seen_at desc, id desc limit 1
  ) l
  cross join lateral (values (1,l.x1),(10,l.x10),(100,l.x100),(1000,l.x1000)) p(size,price)
  where p.price > 0
$$;
revoke all on function public.latest_lots(integer[]) from public, anon;
grant execute on function public.latest_lots(integer[]) to authenticated;
