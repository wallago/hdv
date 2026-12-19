-- Draconiros only. Preserve the existing owner RLS on lots and checks.
create function public.scan_market() returns jsonb
language sql stable security invoker set search_path = ''
as $$
  with latest as (
    select distinct on (item_id) item_id, seen_at, x1, x10, x100, x1000
    from public.lots where seen_at > now() - interval '24 hours'
    order by item_id, seen_at desc, id desc
  ), offers as (
    select item_id, seen_at, p.lot_size, p.price
    from latest cross join lateral
      (values (1,x1),(10,x10),(100,x100),(1000,x1000)) p(lot_size,price)
    where p.price > 0
  )
  select jsonb_build_object(
    'local', coalesce((select jsonb_agg(o) from offers o),'[]'),
    'checks', coalesce((select jsonb_agg(c) from public.price_checks c
      where server_id=3 and (checked_at > now() - interval '24 hours'
        or exists (select from latest where latest.item_id=c.item_id))),'[]')
  )
$$;
revoke all on function public.scan_market() from public, anon;
grant execute on function public.scan_market() to authenticated;

create function public.manual_price(item integer, size integer, total bigint) returns boolean
language sql security invoker set search_path = ''
as $$
  insert into public.price_checks(item_id,lot_size,source,price,recorded_at)
  values(item,size,'manual',total,now())
  on conflict (server_id,item_id,lot_size,source) do update
    set price=excluded.price, recorded_at=now(), checked_at=now()
  returning true
$$;

create function public.cache_prices(item integer, prices jsonb) returns boolean
language plpgsql security invoker set search_path = ''
as $$
begin
  -- A missing lot clears an older remote observation. Reject ambiguous DST times.
  insert into public.price_checks(item_id,lot_size,source,price,recorded_at)
  select item, size, 'astrub', nullif(r.price,0),
    case when (stamp at time zone 'Europe/Paris') = r.recorded_at
      and ((stamp - interval '1 hour') at time zone 'Europe/Paris') <> r.recorded_at
      then stamp end
  from unnest(array[1,10,100,1000]) s(size)
  left join jsonb_to_recordset(prices) r(lot_size integer,price bigint,recorded_at timestamp)
    on r.lot_size = size
  cross join lateral (select r.recorded_at at time zone 'Europe/Paris' as stamp) t
  on conflict (server_id,item_id,lot_size,source) do update
    set price=excluded.price, recorded_at=excluded.recorded_at, checked_at=now();
  delete from public.price_requests where item_id=item;
  return true;
end
$$;

create function public.requested_items() returns jsonb
language sql stable security invoker set search_path = ''
as $$
  select coalesce(jsonb_agg(item_id order by requested_at),'[]') from public.price_requests
$$;
revoke all on function public.cache_prices(integer,jsonb), public.manual_price(integer,integer,bigint),
  public.requested_items() from public,anon,authenticated;
grant execute on function public.cache_prices(integer,jsonb), public.manual_price(integer,integer,bigint),
  public.requested_items() to service_role;
