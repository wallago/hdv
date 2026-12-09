import { useCallback, useEffect, useState } from "react";
import type { Deal, NameLookup } from "../deals";
import { ItemName } from "./ItemName";

/** Margins to filter on, as fractions. */
const MARGINS = [0.05, 0.1, 0.2, 0.3, 0.5];

/** Below this, the average barely moved over two weeks. */
const STEADY = 0.05;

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

/** Whether the item's average holds steady, from its two-week history. */
export function stability(deal: Deal): string {
  if (deal.average_spread === null || (deal.average_days ?? 0) < 2) {
    return "new";
  }
  return deal.average_spread < STEADY ? "steady" : `moves ±${percent(deal.average_spread)}`;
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
  const [deals, setDeals] = useState<Deal[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    setError(null);
    load(minMargin)
      .then(setDeals)
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : "Failed"));
  }, [load, minMargin]);

  useEffect(refresh, [refresh]);

  return (
    <section>
      <div className="toolbar">
        <label>
          Margin at least{" "}
          <select value={minMargin} onChange={(event) => setMinMargin(Number(event.target.value))}>
            {MARGINS.map((margin) => (
              <option key={margin} value={margin}>
                {percent(margin)}
              </option>
            ))}
          </select>
        </label>
        <button type="button" onClick={refresh}>
          Refresh
        </button>
      </div>
      <p className="hint">
        Estimated profit assumes resale at the game's average, less the 2% listing tax. Check the
        trend and stability before buying: an average is not a guaranteed sale price.
      </p>
      {error !== null && <p role="alert">{error}</p>}
      {deals === null && error === null && <p>Loading…</p>}
      {deals?.length === 0 && (
        <p>No deal yet. Run the sniffer and browse the HDV to bring prices in.</p>
      )}
      {deals !== null && deals.length > 0 && (
        <div className="scroll">
          <table>
            <thead>
              <tr>
                <th scope="col">Item</th>
                <th scope="col">Lot</th>
                <th scope="col">Price</th>
                <th scope="col">Per unit</th>
                <th scope="col">Average</th>
                <th scope="col">Profit</th>
                <th scope="col">Margin</th>
                <th scope="col">Trend (7d)</th>
                <th scope="col">Stability</th>
                <th scope="col">Seen</th>
              </tr>
            </thead>
            <tbody>
              {deals.map((deal) => (
                <tr key={`${deal.item_id}-${deal.lot_size}`}>
                  <td>
                    <ItemName itemId={deal.item_id} lookup={names} />
                  </td>
                  <td>×{deal.lot_size}</td>
                  <td>{kamas(deal.lot_price)}</td>
                  <td>{kamas(deal.unit_price)}</td>
                  <td>{kamas(deal.average_price)}</td>
                  <td>{kamas(deal.profit)}</td>
                  <td>{percent(deal.margin)}</td>
                  <td>{trend(deal)}</td>
                  <td>{stability(deal)}</td>
                  <td>{ago(deal.seen_at)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
