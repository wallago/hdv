import { duration, kamas, LOW_CONFIDENCE, type Move, type NameLookup, percent } from "../moves";
import { ItemName } from "./ItemName";
import { Sparkline } from "./Sparkline";

/** The colour class of a liquidity level. */
function liquidityClass(move: Move): string {
  switch (move.liquidity) {
    case "very high":
    case "high":
      return "up";
    case "medium":
      return "steady";
    case "low":
      return "moves";
    default:
      return "new";
  }
}

/** The colour class of a risk level. */
function riskClass(move: Move): string {
  switch (move.risk) {
    case "stable":
    case "moderate":
      return "steady";
    case "volatile":
      return "moves";
    case "extreme":
      return "bad";
    default:
      return "new";
  }
}

/** How a move sells, in words: `sells in ~5 h (900/day)`. */
export function sellsIn(hours: number | null, move: Move): string {
  if (move.sold_per_day === null) {
    return "sales not read yet";
  }
  return `sells in ~${duration(hours)} (${kamas(move.sold_per_day)}/day)`;
}

/**
 * One move, most important first: the profit, then how fast it sells, then
 * what to buy, then the risk.
 */
export function MoveCard({
  move,
  names,
  lots = move.lots,
  invest = move.invest,
  profit = move.profit,
  hours = move.sell_hours,
}: {
  move: Move;
  names: NameLookup;
  lots?: number;
  invest?: number;
  profit?: number;
  hours?: number | null;
}) {
  const low = move.confidence < LOW_CONFIDENCE;
  return (
    <li className={move.fits ? "deal" : "deal slow"}>
      <div className="line">
        <span className="name">
          <ItemName itemId={move.item_id} lookup={names} />
        </span>
        <Sparkline prices={move.history} />
        <strong className="profit">+{kamas(profit)}</strong>
      </div>
      <div className="meta">
        <span className={liquidityClass(move)}>
          {move.liquidity} liquidity, {sellsIn(hours, move)}
        </span>
      </div>
      <div className="meta">
        <span className="margin">
          Buy {lots} × {move.lot_size} for {kamas(invest)}
        </span>
        <span>+{percent(move.roi)}</span>
        <span>
          pay ≤ {kamas(move.max_unit_price)}/u, resell ~{kamas(move.sell_price)}
        </span>
      </div>
      <div className="meta">
        <span className={riskClass(move)}>
          {move.risk}
          {move.volatility !== null && ` ±${percent(move.volatility)}`}
        </span>
        <span className={low ? "bad" : undefined}>
          confidence {percent(move.confidence)}
          {low && " (low)"}
        </span>
        {!move.fits && <span className="moves">slower than your limit</span>}
      </div>
    </li>
  );
}
