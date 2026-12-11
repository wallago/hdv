import { useCallback, useEffect, useState } from "react";
import type { Deal, NameLookup } from "../deals";
import { ItemName } from "./ItemName";
import { MonthChange, Sparkline, TrendBadge } from "./Trend";

/** Margins to filter on, as fractions. */
const MARGINS = [0.05, 0.1, 0.2, 0.3, 0.5];

/** From this margin up, a deal stands out in the list. */
const BIG_MARGIN = 0.3;

/** Kamas the way the game writes them: `1 234 567`. */
export function kamas(value: number): string {
  return Math.round(value)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/g, " ");
}

/** `0.153` as `15%`. */
function percent(value: number): string {
  return `${Math.round(value * 100)}%`;
}

/** How long ago `iso` was, roughly: `5 min ago`, `3 h ago`, `2 d ago`. */
export function ago(iso: string, now: number = Date.now()): string {
  const minutes = Math.max(0, Math.round((now - Date.parse(iso)) / 60_000));
  if (minutes < 60) {
    return `${minutes} min ago`;
  }
  const hours = Math.round(minutes / 60);
  return hours < 48 ? `${hours} h ago` : `${Math.round(hours / 24)} d ago`;
}

/** The count, best profit, best margin and falling items of the deals shown. */
function Summary({ deals }: { deals: Deal[] }) {
  const best = Math.max(0, ...deals.map((deal) => deal.profit));
  const margin = Math.max(0, ...deals.map((deal) => deal.margin));
  const falling = deals.filter((deal) => deal.trend === "falling").length;
  return (
    <div className="summary">
      <div className="tiles">
        <div className="tile">
          <span>Deals</span>
          <strong>{deals.length}</strong>
        </div>
        <div className="tile">
          <span>Max profit</span>
          <strong className="good">{kamas(best)}</strong>
        </div>
        <div className="tile">
          <span>Max margin</span>
          <strong>{percent(margin)}</strong>
        </div>
        <div className="tile">
          <span>Falling</span>
          <strong className={falling > 0 ? "bad" : undefined}>{falling}</strong>
        </div>
      </div>
    </div>
  );
}

/** One deal: the item, its price line and its profit, then the lot's numbers. */
function DealRow({ deal, names }: { deal: Deal; names: NameLookup }) {
  return (
    <li className="deal">
      <div className="line">
        <span className="name">
          <ItemName itemId={deal.item_id} lookup={names} />
        </span>
        <Sparkline fields={deal} />
        <strong className="profit">+{kamas(deal.profit)}</strong>
      </div>
      <div className="meta">
        <span>
          ×{deal.lot_size} for {kamas(deal.lot_price)}
        </span>
        <span>{kamas(deal.unit_price)} each</span>
        <span>avg {kamas(deal.average_price)}</span>
        <span className={deal.margin >= BIG_MARGIN ? "margin big" : "margin"}>
          {percent(deal.margin)}
        </span>
        <TrendBadge fields={deal} />
        <MonthChange fields={deal} />
        <span>{ago(deal.seen_at)}</span>
      </div>
    </li>
  );
}

/** Direction of the average over the latest week compared with the previous week. */
export function trend(deal: Deal): string {
  if (deal.trend === null) {
    return "not enough history";
  }
  if (deal.trend > 0.03) {
    return `rising ${percent(deal.trend)}`;
  }
  if (deal.trend < -0.03) {
    return `falling ${percent(Math.abs(deal.trend))}`;
  }
  return "flat";
}

/** The best deals: lots priced under the average, most profit first. */
export function Deals({
  load,
  names,
}: {
  load: (minMargin: number) => Promise<Deal[]>;
  names: NameLookup;
}) {
  const [minMargin, setMinMargin] = useState(0.1);
  const [skipFalling, setSkipFalling] = useState(false);
  const [deals, setDeals] = useState<Deal[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const refresh = useCallback(() => {
    setError(null);
    setLoading(true);
    load(minMargin)
      .then(setDeals)
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : "Failed"))
      .finally(() => setLoading(false));
  }, [load, minMargin]);

  useEffect(refresh, [refresh]);

  const shown = deals?.filter((deal) => !(skipFalling && deal.trend === "falling")) ?? null;

  return (
    <section>
      <div className="toolbar">
        <fieldset className="chips">
          <legend>Margin at least</legend>
          {MARGINS.map((margin) => (
            <button
              type="button"
              key={margin}
              className={margin === minMargin ? "chip on" : "chip"}
              aria-pressed={margin === minMargin}
              onClick={() => setMinMargin(margin)}
            >
              {percent(margin)}
            </button>
          ))}
        </fieldset>
        <button
          type="button"
          className={skipFalling ? "chip toggle on" : "chip toggle"}
          aria-pressed={skipFalling}
          onClick={() => setSkipFalling(!skipFalling)}
        >
          Skip falling
        </button>
        <button
          type="button"
          className={loading ? "icon spin" : "icon"}
          aria-label="Refresh"
          onClick={refresh}
        >
          ⟳
        </button>
      </div>
      {error !== null && (
        <p className="status error" role="alert">
          {error}
        </p>
      )}
      {deals === null && error === null && <p className="empty">Loading…</p>}
      {deals?.length === 0 && (
        <p className="empty">No deal yet. Run the sniffer and browse the HDV to bring prices in.</p>
      )}
      {deals !== null && deals.length > 0 && shown?.length === 0 && (
        <p className="empty">Every deal at this margin is on a falling item.</p>
      )}
      {shown !== null && shown.length > 0 && (
        <>
          <Summary deals={shown} />
          <h2>Under the average</h2>
          <ul aria-label="Deals">
            {shown.map((deal) => (
              <DealRow key={`${deal.item_id}-${deal.lot_size}`} deal={deal} names={names} />
            ))}
          </ul>
        </>
      )}
      <p className="hint">
        Profit is what reselling the lot unit by unit at the game's average would bring, after the
        2% listing tax. The trend is the slope of the game's daily average over two weeks: a deal on
        a falling item may have to be resold under today's average.
      </p>
    </section>
  );
}
