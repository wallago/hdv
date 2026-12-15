import { duration, kamas, LOW_CONFIDENCE, type Move, type NameLookup, percent } from "../moves";
import { ItemName } from "./ItemName";
import { Sparkline } from "./Sparkline";

/** Share of the resale price the HDV keeps when listing. */
const TAX = 0.02;

/** `100` as `×100`. */
function lot(size: number): string {
  return `×${size}`;
}

/** Kamas kept on one line: `8 790` never splits at its space. */
function Num({ value }: { value: number }) {
  return <span className="num">{kamas(value)}</span>;
}

/** `1` as `1 lot`, `3` as `3 lots`. */
function lots(count: number): string {
  return count === 1 ? "1 lot" : `${count} lots`;
}

/** How fast it sells, in words, and its colour class. */
function demand(move: Move): [string, string] {
  if (move.sold_per_day === null) {
    return ["Sales not read yet: open its price chart in game", "new"];
  }
  const pace = `${kamas(move.sold_per_day)} sold per day in the HDV`;
  switch (move.liquidity) {
    case "very high":
      return [`Sells very fast: ${pace}`, "up"];
    case "high":
      return [`Sells fast: ${pace}`, "up"];
    case "medium":
      return [`Sells steadily: ${pace}`, "steady"];
    default:
      return [`Sells slowly: ${pace}`, "moves"];
  }
}

/** What the price history means for the plan, in words, and its colour class. */
function risk(move: Move): [string, string] {
  const swing = move.volatility === null ? "" : ` (±${percent(move.volatility)} over 2 weeks)`;
  switch (move.risk) {
    case "stable":
      return [`Steady price${swing}`, "steady"];
    case "moderate":
      return [`Price moves a little${swing}`, "steady"];
    case "volatile":
      return [`Price swings${swing}: you may have to sell a bit lower`, "moves"];
    case "extreme":
      return [`Very unstable price${swing}: you may have to sell lower or wait longer`, "bad"];
    default:
      return ["Not enough price history yet", "new"];
  }
}

/**
 * One move as a plan to follow: what to buy and the most to pay, how to
 * resell, how long to wait, and what it should bring, then the risks.
 */
export function MoveCard({
  move,
  names,
  lots: count = move.lots,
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
  const size = move.lot_size;
  const resale = move.sell_price * size;
  const back = resale * (1 - TAX);
  const [pace, paceClass] = demand(move);
  const [danger, dangerClass] = risk(move);
  const low = move.confidence < LOW_CONFIDENCE;
  return (
    <li className={move.fits ? "move" : "move slow"}>
      <div className="line">
        <span className="name">
          <ItemName itemId={move.item_id} lookup={names} />
        </span>
        <Sparkline prices={move.history} />
      </div>
      <dl className="steps">
        <div>
          <dt className="step">Buy</dt>
          <dd>
            <strong>
              {lots(count)} of {lot(size)}
            </strong>{" "}
            for <Num value={invest} /> kamas
            <div className="note">
              Cheapest {lot(size)} now: <Num value={move.lot_price} />. Stop if a lot costs more
              than <Num value={move.max_unit_price * size} /> (<Num value={move.max_unit_price} />{" "}
              each).
            </div>
          </dd>
        </div>
        <div>
          <dt className="step">Sell</dt>
          <dd>
            <strong>
              Put them back on sale as {lot(size)} at ~<Num value={resale} />
            </strong>{" "}
            (<Num value={move.sell_price} /> each)
            <div className="note">
              You get <Num value={back} /> per lot after the 2% listing fee.
            </div>
          </dd>
        </div>
        <div>
          <dt className="step">Wait</dt>
          <dd>
            <strong>About {duration(hours)}</strong> for them all to sell
            <div className={`note ${paceClass}`}>{pace}</div>
          </dd>
        </div>
      </dl>
      <div className="result">
        <span>Profit once all sold</span>
        <strong className="profit">
          +<Num value={profit} /> kamas <small>(+{percent(move.roi)})</small>
        </strong>
      </div>
      <div className={`meta ${dangerClass}`}>{danger}</div>
      {low && <div className="meta bad">Little data on this item: treat the numbers as rough.</div>}
      {!move.fits && <div className="meta moves">Slower than the time you chose.</div>}
    </li>
  );
}
