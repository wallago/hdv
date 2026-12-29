-- A good margin is worth little on an item nobody buys. Also return how many
-- units of each item the whole HDV sells per day, over the 7 full days before
-- its price chart was last read. The chart skips days without a sale, so
-- divide by 7 rather than average the rows. Average prices keep two decimals:
-- the app sells lots of 1000 at them, and a unit can cost 1.4 K.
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
  ), charts as (
    select item_id, day, price, sold,
      (max(seen_at) over (partition by item_id) at time zone 'utc')::date as read_day
    from public.averages where day > current_date - 16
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
        sum(price * sold) filter (where sold > 0 and day > current_date - 8)::numeric
          / nullif(sum(sold) filter (where day > current_date - 8), 0),
        avg(price) filter (where day > current_date - 8)), 2) as price,
        -- Null, not zero, when the chart is too old to tell.
        case when max(read_day) > current_date - 8 then round(coalesce(
          sum(sold) filter (where day >= read_day - 7 and day < read_day), 0) / 7.0, 2)
        end as sold_per_day
      from charts
      group by item_id
      having max(day) > current_date - 8) a),'[]')
  )
$$;
