import { useCallback, useEffect, useState } from "react";
import type { Direction, ItemTrend, NameLookup } from "../deals";
import { kamas } from "./Deals";
import { ItemName } from "./ItemName";
import { MonthChange, Sparkline, TrendBadge } from "./Trend";

/** The two lists, as their chips read. */
const DIRECTIONS: { direction: Direction; label: string }[] = [
  { direction: "rising", label: "Rising" },
  { direction: "falling", label: "Falling" },
];

/** One mover: the item, its price line and trend, then its numbers. */
function MoverRow({ mover, names }: { mover: ItemTrend; names: NameLookup }) {
  return (
    <li className="deal">
      <div className="line">
        <span className="name">
          <ItemName itemId={mover.item_id} lookup={names} />
        </span>
        <Sparkline fields={mover} />
        <TrendBadge fields={mover} />
      </div>
      <div className="meta">
        <span>avg {kamas(mover.average_price)}</span>
        <MonthChange fields={mover} />
        <span>{mover.days} days</span>
      </div>
    </li>
  );
}

/** The items whose average moves fastest, up or down, over two weeks. */
export function Movers({
  load,
  names,
}: {
  load: (direction: Direction) => Promise<ItemTrend[]>;
  names: NameLookup;
}) {
  const [direction, setDirection] = useState<Direction>("rising");
  const [movers, setMovers] = useState<ItemTrend[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    setError(null);
    load(direction)
      .then(setMovers)
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : "Failed"));
  }, [load, direction]);

  useEffect(refresh, [refresh]);

  return (
    <section>
      <h2>Market movers</h2>
      <fieldset className="chips">
        <legend>Trend</legend>
        {DIRECTIONS.map((choice) => (
          <button
            type="button"
            key={choice.direction}
            className={choice.direction === direction ? "chip on" : "chip"}
            aria-pressed={choice.direction === direction}
            onClick={() => setDirection(choice.direction)}
          >
            {choice.label}
          </button>
        ))}
      </fieldset>
      {error !== null && (
        <p className="status error" role="alert">
          {error}
        </p>
      )}
      {movers?.length === 0 && (
        <p className="empty">
          No {direction} item yet. Trends need five days of averages: click items in the HDV.
        </p>
      )}
      {movers !== null && movers.length > 0 && (
        <ul aria-label="Market movers">
          {movers.map((mover) => (
            <MoverRow key={mover.item_id} mover={mover} names={names} />
          ))}
        </ul>
      )}
    </section>
  );
}
