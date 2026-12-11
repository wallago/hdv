import type { Backend, Deal, Direction, ItemTrend } from "./deals";

/** A deal on Bois Vermoulu: ×100 at 100 000, average 1 222. */
export function deal(overrides: Partial<Deal> = {}): Deal {
  return {
    item_id: 16487,
    item_type: 38,
    seen_at: new Date(Date.now() - 5 * 60_000).toISOString(),
    lot_size: 100,
    lot_price: 100_000,
    unit_price: 1000,
    average_price: 1222,
    profit: 19_756,
    margin: 0.1976,
    average_days: 7,
    average_spread: 0.02,
    trend: "flat",
    week_change: 0.004,
    month_change: -0.01,
    volatility: 0.02,
    history: [1230, 1215, 1222],
    ...overrides,
  };
}

/** Bois Vermoulu rising 8% a week, average 1 222. */
export function trend(overrides: Partial<ItemTrend> = {}): ItemTrend {
  return {
    item_id: 16487,
    average_price: 1222,
    days: 21,
    trend: "rising",
    week_change: 0.083,
    month_change: 0.12,
    volatility: 0.06,
    history: [1000, 1100, 1222],
    ...overrides,
  };
}

/**
 * A backend held in memory: `deals` and `trends` are served to whoever signs
 * in with "secret".
 */
export function fakeBackend(
  deals: Deal[],
  signedIn = false,
  trends: ItemTrend[] = [],
): Backend & { calls: number[]; directions: Direction[] } {
  let listener: ((signedIn: boolean) => void) | null = null;
  let state = signedIn;
  const calls: number[] = [];
  const directions: Direction[] = [];
  return {
    calls,
    directions,
    signedIn: async () => state,
    onAuthChange(next) {
      listener = next;
      return () => {
        listener = null;
      };
    },
    async signIn(_email, password) {
      if (password !== "secret") {
        return "Invalid login credentials";
      }
      state = true;
      listener?.(true);
      return null;
    },
    async signOut() {
      state = false;
      listener?.(false);
    },
    async deals(minMargin) {
      calls.push(minMargin);
      return deals.filter((deal) => deal.margin >= minMargin);
    },
    async movers(direction) {
      directions.push(direction);
      return trends.filter((item) => item.trend === direction);
    },
  };
}
