import { expect, test } from "vitest";
import { buy, calculate, evidence, type Lot, type Recipe, type Snapshot, speed } from "./market";
import { availableBudget, emptyProfile, readProfile } from "./profile";

const now = Date.parse("2026-12-18T16:30:00+01:00");
const at = new Date(now - 60000).toISOString();
function lot(item_id: number, lot_size: number, price: number): Lot {
  return { item_id, lot_size, price, seen_at: at };
}
const local = [lot(13919, 1, 1487), lot(13919, 10, 7889), lot(44, 1, 20000)];
const averages = [
  { item_id: 13919, price: 1500 },
  { item_id: 44, price: 20000 },
];
const snapshot: Snapshot = {
  local,
  checks: local.map((row) => ({ ...row, source: "astrub", recorded_at: at })),
  averages,
};
const profile = { ...emptyProfile, jobs: { Forgeron: 7 } };
const recipe: Recipe = {
  id: 44,
  job: "Forgeron",
  level: 7,
  name: "Example",
  ingredients: [{ id: 13919, quantity: 12 }],
};
function calc(s = snapshot, budget = 500000, includeLocal = false) {
  return calculate(evidence(s, now), [recipe], profile, budget, includeLocal);
}

test("mixes packs and singles, including surplus when cheaper", () => {
  const rows = evidence(snapshot, now).filter((row) => row.item_id === 13919);
  expect(buy(rows, 12)?.cost).toBe(7889 + 2 * 1487);
  expect(buy(rows, 9)?.cost).toBe(7889);
  expect(buy([], 1)).toBeNull();
});
test("charges each smaller listing and reserves fees before proposing a split", () => {
  expect(calc().splits[0]).toMatchObject({ fee: 290, profit: 6691, listings: 10 });
  expect(calc(snapshot, 8178).splits).toHaveLength(0);
  expect(calc(snapshot, 8179).splits).toHaveLength(1);
});
test("checks level, costs and output without historical sales", () => {
  expect(calc().crafts[0]).toMatchObject({ fee: 400, cost: 10863, profit: 8737 });
  expect(calc(snapshot, 11262).crafts).toHaveLength(0);
  expect(
    calculate(evidence(snapshot, now), [recipe], emptyProfile, 500000, false).crafts,
  ).toHaveLength(0);
  expect(calc({ ...snapshot, local: local.slice(0, 2) }).missing).toEqual([
    { id: 44, recipes: 1, unlocks: 1 },
  ]);
});
test("one fresh lot cannot verify a stale one", () => {
  const stale = {
    local,
    averages,
    checks: snapshot.checks.map((row) =>
      row.lot_size === 10 ? { ...row, recorded_at: "2026-11-11T15:37:27+01:00" } : row,
    ),
  };
  expect(calc(stale).splits).toHaveLength(0);
  expect(calc(stale, 500000, true).splits[0]?.verified).toBe(false);
  expect(
    calc(
      { ...stale, local: local.map((row) => ({ ...row, seen_at: "2026-11-11T15:37:27+01:00" })) },
      500000,
      true,
    ).splits,
  ).toHaveLength(0);
});
test("missing, changed, future and aging prices never verify", () => {
  for (const patch of [
    { price: null },
    { price: 3 },
    { recorded_at: null },
    { recorded_at: new Date(now + 1000).toISOString() },
    { recorded_at: new Date(now - 21600000).toISOString() },
  ]) {
    expect(
      calc({ ...snapshot, checks: snapshot.checks.map((row) => ({ ...row, ...patch })) }).splits,
    ).toHaveLength(0);
  }
});
test("a newer manual price blocks even the local mode", () => {
  const checks = [
    ...snapshot.checks,
    { item_id: 13919, lot_size: 10, price: 7889, recorded_at: at, source: "manual" as const },
  ];
  expect(calc({ ...snapshot, checks }, 500000, true).splits).toHaveLength(0);
});
test("wallet, reserve and invalid stored levels", () => {
  const p = readProfile({ wallet: 500000, reserve: 50000, level: 85, jobs: { Paysan: 201 } });
  expect(p.jobs).toEqual({});
  expect(availableBudget(p)).toBe(450000);
  expect(availableBudget({ ...p, reserve: 600000 })).toBe(0);
});

test("matches the Astrub craft fee and profit for a 9489 K sale", () => {
  const sample = [lot(44, 1, 9489), lot(13919, 1, 7335)];
  const rows = evidence({ local: sample, checks: [], averages }, now);
  const single = { ...recipe, ingredients: [{ id: 13919, quantity: 1 }] };
  const result = calculate(rows, [single], profile, 500000, true);
  expect(result.crafts[0]).toMatchObject({ cost: 7335, fee: 189, profit: 1965 });
  expect(((result.crafts[0]?.roi ?? 0) * 100).toFixed(1)).toBe("26.8");
});

test("Astrub alone prices a craft or split but never verifies it", () => {
  const result = calc({ ...snapshot, local: [] }, 400000, true);
  expect(result.splits[0]).toMatchObject({
    verified: false,
    profit: 6691,
    sale: { source: "Astrub" },
  });
  expect(result.crafts[0]).toMatchObject({ verified: false, profit: 8737 });
  expect(calc({ ...snapshot, local: [] }).splits).toHaveLength(0);
});
test("use a 6h03 scan, exclude expired and future prices", () => {
  for (const hours of [6.05, 24, 168, 169, -1]) {
    const time = new Date(now - hours * 3600000).toISOString();
    const scan = local.map((row) => ({ ...row, seen_at: time }));
    for (const data of [
      { local: scan, checks: [], averages },
      {
        local: [],
        checks: snapshot.checks.map((row) => ({ ...row, recorded_at: time })),
        averages,
      },
    ]) {
      expect(calc(data, 400000, true).splits).toHaveLength(hours >= 0 && hours <= 168 ? 1 : 0);
    }
  }
});
test("newer Astrub quote wins once per lot and mismatches are unverified", () => {
  const checks = snapshot.checks.map((row) => ({
    ...row,
    recorded_at: new Date(now).toISOString(),
    price: row.lot_size === 10 ? 7000 : row.price,
  }));
  const result = calc({ ...snapshot, checks }, 400000, true);
  expect(result.splits).toHaveLength(1);
  expect(result.splits[0]).toMatchObject({ cost: 7000, verified: false });
  expect(result.stats).toMatchObject({ lots: 3, items: 2, splits: { incomplete: 1 } });
  expect(calc(snapshot, 10).stats.splits.overBudget).toBe(1);
  expect(calc({ local: [], checks: [], averages }).stats.crafts.incomplete).toBe(1);
});
test("leaves out sales far above the chart average, or with no chart", () => {
  const troll = { ...snapshot, averages: [{ item_id: 13919, price: 100 }, ...averages.slice(1)] };
  expect(calc(troll).splits).toHaveLength(0);
  expect(calc({ ...snapshot, averages: [] }).splits).toHaveLength(0);
  expect(calc({ ...snapshot, averages: [] }).crafts).toHaveLength(0);
});

test("counts a craft nobody pays for apart from missing prices", () => {
  for (const chart of [[], [{ item_id: 44, price: 100 }]]) {
    const result = calc({ ...snapshot, averages: chart });
    expect(result.stats.crafts).toMatchObject({ untrusted: 1, incomplete: 0 });
    expect(result.missing).toEqual([]);
  }
});
test("lists first the items that complete a recipe on their own", () => {
  const needs = (id: number, ...parts: number[]) => ({
    ...recipe,
    id,
    ingredients: parts.map((part) => ({ id: part, quantity: 1 })),
  });
  const recipes = [needs(44, 7), needs(50, 8), needs(51, 8)];
  const { missing } = calculate(evidence(snapshot, now), recipes, profile, 500000, false);
  expect(missing).toEqual([
    { id: 7, recipes: 1, unlocks: 1 },
    { id: 8, recipes: 2, unlocks: 0 },
    { id: 50, recipes: 1, unlocks: 0 },
    { id: 51, recipes: 1, unlocks: 0 },
  ]);
});

test("ranks by profit per day, so a slow seller drops below a smaller fast one", () => {
  const rows = [lot(1, 100, 10000), lot(1, 1000, 15000), lot(2, 10, 4000), lot(2, 100, 20000)];
  const market = (slow: number | null) =>
    calc(
      {
        local: rows,
        checks: [],
        averages: [
          { item_id: 1, price: 100, sold_per_day: slow },
          { item_id: 2, price: 400, sold_per_day: 5000 },
        ],
      },
      500000,
      true,
    ).splits;
  const deals = market(250);
  expect(deals.map((d) => [d.sale.item_id, d.profit, d.days])).toEqual([
    [2, 19200, 0.1],
    [1, 83000, 20],
  ]);
  // The same item wins once enough people buy it.
  expect(market(5000)[0]?.sale.item_id).toBe(1);
  // No chart to tell: unknown, not slow.
  expect(market(null).find((d) => d.sale.item_id === 1)?.days).toBeNull();
  // Nobody bought any all week: last, and still a number to sort by.
  expect(market(0).at(-1)).toMatchObject({ sale: { item_id: 1 }, days: Number.POSITIVE_INFINITY });
});
test("names the sale speed from the days to sell", () => {
  expect([0.1, 1, 1.1, 7, 7.1, Number.POSITIVE_INFINITY, null].map(speed)).toEqual([
    "fast",
    "fast",
    "medium",
    "medium",
    "slow",
    "slow",
    "unknown",
  ]);
});

test("sells at the weekly average when today's price is above it", () => {
  const sold = (single: number, sword: number) =>
    calc({
      ...snapshot,
      averages: [
        { item_id: 13919, price: single },
        { item_id: 44, price: sword },
      ],
    });
  const { splits, crafts } = sold(1400.4, 15000);
  expect(splits[0]).toMatchObject({ price: 1400, fee: 280, profit: 5831, sale: { price: 1487 } });
  expect(crafts[0]).toMatchObject({ price: 15000, fee: 300, profit: 3837 });
  // Never above today's cheapest listing.
  expect(sold(3000, 40000).splits[0]).toMatchObject({ price: 1487, profit: 6691 });
  // A craft that only paid at today's price is no longer one.
  const thin = { ...snapshot, checks: [], local: [...local.slice(0, 2), lot(44, 1, 12000)] };
  const low = [{ item_id: 44, price: 11000 }];
  expect(calc(thin, 500000, true).crafts).toHaveLength(1);
  expect(calc({ ...thin, averages: low }, 500000, true).crafts).toHaveLength(0);
});

test("splits only into ten listings and never skips a missing lot size", () => {
  const rows = [lot(1, 1, 100), lot(1, 10, 800), lot(1, 100, 6000), lot(1, 1000, 40000)];
  const compare = (local: Lot[]) =>
    calc({ local, checks: [], averages: [{ item_id: 1, price: 100 }] }, 500000, true);
  const deals = compare(rows).splits;
  expect(deals.map((d) => d.sale.lot_size).sort((a, b) => a - b)).toEqual([1, 10, 100]);
  expect(deals.every((d) => d.listings === 10)).toBe(true);
  const gap = compare(rows.filter((row) => row.lot_size === 1 || row.lot_size === 1000));
  expect(gap.splits).toHaveLength(0);
  expect(gap.stats.splits.incomplete).toBe(1);
});
