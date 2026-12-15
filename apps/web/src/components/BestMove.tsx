import { duration, kamas, type Move, type NameLookup, percent, plan } from "../moves";
import { MoveCard } from "./MoveCard";

/** The first page: what to do with the whole budget, right now. */
export function BestMove({
  moves,
  budget,
  names,
}: {
  moves: Move[];
  budget: number;
  names: NameLookup;
}) {
  const result = plan(moves, budget);
  if (result.steps.length === 0) {
    return (
      <p className="empty">
        No move to trust with {kamas(budget)} kamas yet. Moves need recent prices and the item's
        sales: open items in the HDV, and click their price chart, with the sniffer on. The All
        moves page lists what is known so far.
      </p>
    );
  }
  const left = budget - result.invest;
  return (
    <section>
      <div className="summary">
        <div className="tiles">
          <div className="tile">
            <span>Profit</span>
            <strong className="good">+{kamas(result.profit)}</strong>
          </div>
          <div className="tile">
            <span>Invest</span>
            <strong>{kamas(result.invest)}</strong>
          </div>
          <div className="tile">
            <span>Back in</span>
            <strong>{duration(result.hours)}</strong>
          </div>
          <div className="tile">
            <span>Return</span>
            <strong>+{percent(result.invest > 0 ? result.profit / result.invest : 0)}</strong>
          </div>
        </div>
        <p className="plan">
          {result.steps.length === 1 ? "Make this move" : `Make these ${result.steps.length} moves`}
          {left > 0 ? `, and keep ${kamas(left)} kamas aside.` : "."}
        </p>
      </div>
      <ol aria-label="Best moves">
        {result.steps.map((step) => (
          <MoveCard
            key={step.move.item_id}
            move={step.move}
            names={names}
            lots={step.lots}
            invest={step.invest}
            profit={step.profit}
            hours={step.hours}
          />
        ))}
      </ol>
      <p className="hint">
        Best first, until the budget runs out. Only the cheapest lot of each item is known: stop
        buying when lots cost more than the card says. Sales are counted by the game's price chart;
        selling times assume you get a fifth of them. Profits are after the 2% listing fee.
      </p>
    </section>
  );
}
