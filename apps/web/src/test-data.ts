import type { Backend, Move, Strategy } from "./moves";

/** A move on Bois Vermoulu: 2 lots of 100 at 100 000, resold at 1 222. */
export function move(overrides: Partial<Move> = {}): Move {
  return {
    item_id: 16487,
    item_type: 38,
    seen_at: new Date(Date.now() - 5 * 60_000).toISOString(),
    lot_size: 100,
    lot_price: 100_000,
    unit_price: 1000,
    max_unit_price: 1140,
    sell_price: 1222,
    unit_profit: 197.6,
    roi: 0.1976,
    lots: 2,
    quantity: 200,
    invest: 200_000,
    profit: 39_512,
    sold_per_day: 900,
    sales_days: 7,
    sell_hours: 26.7,
    liquidity: "high",
    volatility: 0.04,
    risk: "stable",
    confidence: 1,
    history: [1230, 1215, 1222],
    score: 30_000,
    fits: true,
    ...overrides,
  };
}

/** One call to `moves`: its budget, strategy and longest selling time. */
export type MovesCall = [number, Strategy, number];

/** A backend held in memory: `moves` are served to whoever signs in with "secret". */
export function fakeBackend(moves: Move[], signedIn = false): Backend & { calls: MovesCall[] } {
  let listener: ((signedIn: boolean) => void) | null = null;
  let state = signedIn;
  const calls: MovesCall[] = [];
  return {
    calls,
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
    async moves(budget, strategy, maxHours) {
      calls.push([budget, strategy, maxHours]);
      return moves;
    },
  };
}
