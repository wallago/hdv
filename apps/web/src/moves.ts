/** How the moves are ranked: profit per day tied up, a mix, or profit alone. */
export type Strategy = "fast" | "balanced" | "max";

/** How easily an item turns back into kamas, from the units sold per day. */
export type Liquidity = "very high" | "high" | "medium" | "low" | "unknown";

/** How much the item's average moved over two weeks. */
export type Risk = "stable" | "moderate" | "volatile" | "extreme" | "unknown";

/** One thing to buy, sized to the budget: a row of the `moves` function. */
export interface Move {
  /** The item's id in the game data. */
  item_id: number;
  /** The item's type (category), if the game sent it. */
  item_type: number | null;
  /** When the sniffer last saw this item in the HDV. */
  seen_at: string;
  /** Units in the lot to buy: 1, 10, 100 or 1000. */
  lot_size: number;
  /** Price of the cheapest lot of that size. */
  lot_price: number;
  /** Price per unit of that lot. */
  unit_price: number;
  /** The most to pay per unit and still keep a 5% margin. */
  max_unit_price: number;
  /** What a unit should resell for. */
  sell_price: number;
  /** Kamas made per unit, after the listing tax. */
  unit_profit: number;
  /** `unit_profit` over `unit_price`. */
  roi: number;
  /** How many lots to buy. */
  lots: number;
  /** Units bought: `lots × lot_size`. */
  quantity: number;
  /** Kamas spent, if every lot costs the cheapest one's price. */
  invest: number;
  /** Kamas made once it has all sold. */
  profit: number;
  /** Units the whole HDV sold per day over the last week; null if never read. */
  sold_per_day: number | null;
  /** Days of the last week with a sales count. */
  sales_days: number;
  /** Hours to sell it all, getting a fifth of the item's sales; null if unknown. */
  sell_hours: number | null;
  /** How easily it sells. */
  liquidity: Liquidity;
  /** Standard deviation over mean of the average, two weeks. */
  volatility: number | null;
  /** `volatility` in words. */
  risk: Risk;
  /** 0 to 1: how fresh and complete the numbers behind it are. */
  confidence: number;
  /** The daily averages of the last 30 days, oldest first. */
  history: number[] | null;
  /** The rank: higher is better, for the strategy asked. */
  score: number;
  /** Whether it should sell within the time asked. */
  fits: boolean;
}

/** What the page needs from the database and the login. */
export interface Backend {
  /** Whether someone is signed in right now. */
  signedIn(): Promise<boolean>;
  /** Calls `listener` on each sign-in and sign-out; returns how to stop. */
  onAuthChange(listener: (signedIn: boolean) => void): () => void;
  /** Signs in; resolves to an error message, or `null` on success. */
  signIn(email: string, password: string): Promise<string | null>;
  /** Signs out. */
  signOut(): Promise<void>;
  /** Every profitable move `budget` allows, best first. */
  moves(budget: number, strategy: Strategy, maxHours: number): Promise<Move[]>;
}

/** Looks an item's name up by id; resolves to `null` when unknown. */
export type NameLookup = (itemId: number) => Promise<string | null>;

/** Below this confidence, a move is flagged and left out of the plan. */
export const LOW_CONFIDENCE = 0.4;

/** One move of the plan, cut down to what was left of the budget. */
export interface Step {
  /** The move. */
  move: Move;
  /** Lots to buy. */
  lots: number;
  /** Kamas spent. */
  invest: number;
  /** Kamas made once sold. */
  profit: number;
  /** Hours to sell it, if known. */
  hours: number | null;
}

/** What to do with the whole budget. */
export interface Plan {
  /** The moves to make, best first. */
  steps: Step[];
  /** Kamas spent. */
  invest: number;
  /** Kamas made once everything has sold. */
  profit: number;
  /** Hours until the slowest step has sold, if known. */
  hours: number | null;
}

/** Whether a move is trusted enough for the plan. */
export function trusted(move: Move): boolean {
  return move.fits && move.confidence >= LOW_CONFIDENCE;
}

/**
 * Spends `budget` on the best moves, in rank order: each takes as many of
 * its lots as what is left allows. Moves that wouldn't sell in time, or with
 * too little data, are left out.
 */
export function plan(moves: Move[], budget: number): Plan {
  const steps: Step[] = [];
  let left = Math.max(0, budget);
  for (const move of moves.filter(trusted)) {
    const lots = Math.min(move.lots, Math.floor(left / move.lot_price));
    if (lots < 1) {
      continue;
    }
    const share = lots / move.lots;
    steps.push({
      move,
      lots,
      invest: lots * move.lot_price,
      profit: Math.round(move.profit * share),
      hours: move.sell_hours === null ? null : move.sell_hours * share,
    });
    left -= lots * move.lot_price;
  }
  const hours = steps.map((step) => step.hours);
  return {
    steps,
    invest: steps.reduce((sum, step) => sum + step.invest, 0),
    profit: steps.reduce((sum, step) => sum + step.profit, 0),
    hours: hours.includes(null) ? null : Math.max(0, ...hours.filter((h) => h !== null)),
  };
}

/** Kamas the way the game writes them: `1 234 567`. */
export function kamas(value: number): string {
  return Math.round(value)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/g, " ");
}

/** `0.153` as `15%`. */
export function percent(value: number): string {
  return `${Math.round(value * 100)}%`;
}

/** A number of hours, roughly: `40 min`, `5 h`, `2 d`; `?` when unknown. */
export function duration(hours: number | null): string {
  if (hours === null) {
    return "?";
  }
  if (hours < 1) {
    return `${Math.max(1, Math.round(hours * 60))} min`;
  }
  return hours < 48 ? `${Math.round(hours)} h` : `${Math.round(hours / 24)} d`;
}

/** How long ago `iso` was, roughly: `5 min ago`, `3 h ago`, `2 d ago`. */
export function ago(iso: string, now: number = Date.now()): string {
  return `${duration(Math.max(0, now - Date.parse(iso)) / 3_600_000)} ago`;
}
