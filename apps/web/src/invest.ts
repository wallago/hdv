import type { Deal } from "./deals";

/** Share of the resale price the HDV keeps when listing. */
const TAX = 0.02;

/** How much a risky pick's return counts, against a safe one's. */
const RISKY_WEIGHT = 0.5;

/** One lot to buy, with what reselling it should bring. */
export interface Pick {
  /** The lot on sale. */
  deal: Deal;
  /** The price per unit to expect when reselling. */
  resale: number;
  /** Kamas made reselling the whole lot at `resale`, after the listing tax. */
  gain: number;
  /** Whether the item's price is steady enough to count on. */
  safe: boolean;
}

/** What a budget buys: the lots, their cost and the expected gain. */
export interface Plan {
  /** The lots to buy, best first. */
  picks: Pick[];
  /** Kamas spent on them. */
  spent: number;
  /** Kamas they should bring back above `spent`. */
  gain: number;
}

/**
 * The price per unit to expect when reselling: the game's average, cut by a
 * week of its fall when the item is falling. A rise is not counted on.
 */
export function resalePrice(deal: Deal): number {
  const fall = deal.trend === "falling" ? Math.min(0, deal.week_change ?? 0) : 0;
  return deal.average_price * (1 + fall);
}

/** Whether a deal's item holds a steady or rising price, with enough history. */
export function isSafe(deal: Deal): boolean {
  return deal.trend === "flat" || deal.trend === "rising";
}

/** A deal as a pick: its resale price, gain and risk. */
export function toPick(deal: Deal): Pick {
  const resale = resalePrice(deal);
  return {
    deal,
    resale,
    gain: Math.round(resale * deal.lot_size * (1 - TAX) - deal.lot_price),
    safe: isSafe(deal),
  };
}

/** How good a pick is: its return on the kamas spent, halved when risky. */
function score(pick: Pick): number {
  return (pick.gain / pick.deal.lot_price) * (pick.safe ? 1 : RISKY_WEIGHT);
}

/**
 * The best lots `budget` can buy: each profitable lot, best score first, as
 * long as it fits what is left. One lot per item, since only the cheapest
 * lot of each size is known.
 */
export function plan(deals: Deal[], budget: number): Plan {
  const candidates = deals
    .map(toPick)
    .filter((pick) => pick.gain > 0)
    .sort((a, b) => score(b) - score(a));
  const picks: Pick[] = [];
  const items = new Set<number>();
  let left = Math.max(0, budget);
  for (const pick of candidates) {
    if (pick.deal.lot_price <= left && !items.has(pick.deal.item_id)) {
      picks.push(pick);
      items.add(pick.deal.item_id);
      left -= pick.deal.lot_price;
    }
  }
  return {
    picks,
    spent: picks.reduce((sum, pick) => sum + pick.deal.lot_price, 0),
    gain: picks.reduce((sum, pick) => sum + pick.gain, 0),
  };
}
