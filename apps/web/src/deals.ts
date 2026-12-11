/**
 * Where an item's average price is heading, from its last 30 days:
 * `new` under 5 days of history, else `volatile`, `rising`, `falling` or `flat`.
 */
export type TrendKind = "rising" | "falling" | "flat" | "volatile" | "new";

/** Which way the market movers list looks. */
export type Direction = "rising" | "falling";

/** The trend columns, shared by a deal and a row of the `trends` view. */
export interface TrendFields {
  /** Where the average is heading; `null` when the item has no recent average. */
  trend: TrendKind | null;
  /** The 14-day fitted change, per week, as a share of the price (0.08 = +8%/week). */
  week_change: number | null;
  /** The latest average against its 30-day mean. */
  month_change: number | null;
  /** Standard deviation over mean of the average, over 30 days. */
  volatility: number | null;
  /** The daily averages of the last 30 days, oldest first. */
  history: number[] | null;
}

/** One item's trend: a row of the `trends` view. */
export interface ItemTrend extends TrendFields {
  /** The item's id in the game data. */
  item_id: number;
  /** The item's latest average price per unit. */
  average_price: number;
  /** Days with an average in the last 30. */
  days: number;
}

/** One lot on sale, against its item's average price: a row of the `deals` view. */
export interface Deal extends TrendFields {
  /** The item's id in the game data. */
  item_id: number;
  /** The item's type (category), if the game sent it. */
  item_type: number | null;
  /** When the sniffer last saw this item in the HDV. */
  seen_at: string;
  /** Units in the lot: 1, 10, 100 or 1000. */
  lot_size: number;
  /** Price of the whole lot. */
  lot_price: number;
  /** Price per unit. */
  unit_price: number;
  /** The game's average price per unit. */
  average_price: number;
  /** Kamas made reselling the lot unit by unit at the average, after the 2% listing tax. */
  profit: number;
  /** `profit` over `lot_price`. */
  margin: number;
  /** Days of average prices in the last two weeks. */
  average_days: number | null;
  /** How much the average moved over two weeks (standard deviation / mean). */
  average_spread: number | null;
  /** Change between the latest 7-day average and the previous 7-day average. */
  trend: number | null;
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
  /** The best deals with at least `minMargin` margin, most profit first. */
  deals(minMargin: number): Promise<Deal[]>;
  /** The items moving most in `direction`, fastest first. */
  movers(direction: Direction): Promise<ItemTrend[]>;
}

/** Looks an item's name up by id; resolves to `null` when unknown. */
export type NameLookup = (itemId: number) => Promise<string | null>;
