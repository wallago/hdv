import { useCallback, useEffect, useState } from "react";
import type { Deal, NameLookup } from "../deals";
import { type Pick, plan } from "../invest";
import { kamas } from "./Deals";
import { ItemName } from "./ItemName";
import { TrendBadge } from "./Trend";

/** Budgets one tap away. */
const BUDGETS = [10_000, 50_000, 100_000, 500_000, 1_000_000];

/** The budget shown before one is typed. */
const DEFAULT_BUDGET = 100_000;

/** Where the last budget is kept between visits. */
const STORAGE_KEY = "hdv.budget";

/** `100000` as `100k`, `1000000` as `1M`. */
function short(value: number): string {
  return value >= 1_000_000 ? `${value / 1_000_000}M` : `${value / 1000}k`;
}

/** The budget saved last time, or the default. */
function savedBudget(): number {
  const saved = Number(globalThis.localStorage?.getItem(STORAGE_KEY));
  return Number.isFinite(saved) && saved > 0 ? saved : DEFAULT_BUDGET;
}

/** One lot to buy: what to buy, for how much, and what reselling brings. */
function PickRow({ pick, names }: { pick: Pick; names: NameLookup }) {
  const { deal } = pick;
  return (
    <li className="deal">
      <div className="line">
        <span className="name">
          <ItemName itemId={deal.item_id} lookup={names} />
        </span>
        <strong className="profit">+{kamas(pick.gain)}</strong>
      </div>
      <div className="meta">
        <span>
          Buy ×{deal.lot_size} for {kamas(deal.lot_price)}
        </span>
        <span>resell ~{kamas(pick.resale)} each</span>
        <span className={pick.safe ? "steady" : "moves"}>{pick.safe ? "safe" : "risky"}</span>
        <TrendBadge fields={deal} />
      </div>
    </li>
  );
}

/** The default page: what to buy with a budget, and what it should bring. */
export function Invest({
  load,
  names,
}: {
  load: (minMargin: number) => Promise<Deal[]>;
  names: NameLookup;
}) {
  const [budget, setBudget] = useState(savedBudget);
  const [deals, setDeals] = useState<Deal[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    setError(null);
    load(0)
      .then(setDeals)
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : "Failed"));
  }, [load]);

  useEffect(refresh, [refresh]);

  const choose = (value: number) => {
    setBudget(value);
    globalThis.localStorage?.setItem(STORAGE_KEY, String(value));
  };

  const result = deals === null ? null : plan(deals, budget);
  const percent = result && result.spent > 0 ? Math.round((result.gain / result.spent) * 100) : 0;

  return (
    <section>
      <label>
        How many kamas do you want to invest?
        <input
          type="number"
          inputMode="numeric"
          min={0}
          step={1000}
          value={budget}
          onChange={(event) => choose(Math.max(0, Number(event.target.value) || 0))}
        />
      </label>
      <fieldset className="chips">
        <legend>Budget</legend>
        {BUDGETS.map((value) => (
          <button
            type="button"
            key={value}
            className={value === budget ? "chip on" : "chip"}
            aria-pressed={value === budget}
            onClick={() => choose(value)}
          >
            {short(value)}
          </button>
        ))}
      </fieldset>
      {error !== null && (
        <p className="status error" role="alert">
          {error}
        </p>
      )}
      {result === null && error === null && <p className="empty">Loading…</p>}
      {result !== null && result.picks.length === 0 && (
        <p className="empty">
          Nothing to buy with {kamas(budget)} kamas yet. Try a bigger budget, or browse the HDV with
          the sniffer on to find more deals.
        </p>
      )}
      {result !== null && result.picks.length > 0 && (
        <>
          <div className="summary">
            <div className="tiles three">
              <div className="tile">
                <span>You spend</span>
                <strong>{kamas(result.spent)}</strong>
              </div>
              <div className="tile">
                <span>You gain</span>
                <strong className="good">+{kamas(result.gain)}</strong>
              </div>
              <div className="tile">
                <span>Return</span>
                <strong>+{percent}%</strong>
              </div>
            </div>
            <p className="plan">
              Buy these {result.picks.length} lots, resell them unit by unit, and you should end up
              with about {kamas(result.spent + result.gain)} kamas.
            </p>
          </div>
          <h2>What to buy</h2>
          <ol aria-label="What to buy">
            {result.picks.map((pick) => (
              <PickRow
                key={`${pick.deal.item_id}-${pick.deal.lot_size}`}
                pick={pick}
                names={names}
              />
            ))}
          </ol>
        </>
      )}
      <p className="hint">
        Best returns first, as many as the budget allows, one lot per item. Safe means the price has
        been flat or rising for two weeks; risky picks count half as much. A falling item is
        expected to resell a week lower. Gains are after the 2% listing tax, and only if each unit
        sells at that price.
      </p>
    </section>
  );
}
