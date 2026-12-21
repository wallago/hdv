-- A listing far above what the item sells for (a troll price like
-- 5 000 015 K) must not rank as the best sale. Also return each item's
-- average unit price over its last 7 chart days, so the app can cap sales.
create or replace function public.scan_market() returns jsonb
language sql stable security invoker set search_path = ''
as $$
  with latest as (
    select distinct on (item_id) item_id, seen_at, x1, x10, x100, x1000
    from public.lots where seen_at >= now() - interval '7 days'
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
      where server_id=3 and (recorded_at >= now() - interval '7 days'
        or exists (select from latest where latest.item_id=c.item_id))
        -- A newer local absence supersedes an older cached listing.
        and not exists (select from latest l where l.item_id=c.item_id
          and c.source='astrub' and l.seen_at >= c.recorded_at
          and coalesce(case c.lot_size when 1 then l.x1 when 10 then l.x10
            when 100 then l.x100 when 1000 then l.x1000 end,0)=0)),'[]'),
    'averages', coalesce((select jsonb_agg(a) from (
      select item_id, round(coalesce(
        sum(price * sold) filter (where sold > 0)::numeric / nullif(sum(sold), 0),
        avg(price)))::bigint as price
      from public.averages where day > current_date - 8
      group by item_id) a),'[]')
  )
$$;
