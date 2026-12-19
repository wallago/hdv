import { expect, test } from "vitest";
import { buy, calculate, evidence, type Lot, type Recipe, type Snapshot } from "./market";
import { availableBudget, emptyProfile, readProfile } from "./profile";

const now = Date.parse("2026-12-18T16:30:00+01:00");
const at = new Date(now - 60000).toISOString();
function lot(item_id: number, lot_size: number, price: number): Lot {
  return { item_id, lot_size, price, seen_at: at };
}
const local = [lot(13919, 1, 1487), lot(13919, 10, 7889), lot(44, 1, 20000)];
const snapshot: Snapshot = {
  local,
  checks: local.map((row) => ({ ...row, source: "astrub", recorded_at: at })),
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
  expect(calc({ ...snapshot, local: local.slice(0, 2) }).missing).toEqual([[44, 1]]);
});
test("one fresh lot cannot verify a stale one", () => {
  const stale = {
    local,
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
      calc({ local, checks: snapshot.checks.map((row) => ({ ...row, ...patch })) }).splits,
    ).toHaveLength(0);
  }
});
test("a newer manual price blocks even the local mode", () => {
  const checks = [
    ...snapshot.checks,
    { item_id: 13919, lot_size: 10, price: 7889, recorded_at: at, source: "manual" as const },
  ];
  expect(calc({ local, checks }, 500000, true).splits).toHaveLength(0);
});
test("wallet, reserve and invalid stored levels", () => {
  const p = readProfile({ wallet: 500000, reserve: 50000, level: 85, jobs: { Paysan: 201 } });
  expect(p.jobs).toEqual({});
  expect(availableBudget({ profile: p, budget: 500000 })).toBe(450000);
  expect(availableBudget({ profile: p, budget: 0 })).toBe(0);
});

test("matches the Astrub craft fee and profit for a 9489 K sale", () => {
  const sample = [lot(44, 1, 9489), lot(13919, 1, 7335)];
  const rows = evidence({ local: sample, checks: [] }, now);
  const single = { ...recipe, ingredients: [{ id: 13919, quantity: 1 }] };
  const result = calculate(rows, [single], profile, 500000, true);
  expect(result.crafts[0]).toMatchObject({ cost: 7335, fee: 189, profit: 1965 });
  expect(((result.crafts[0]?.roi ?? 0) * 100).toFixed(1)).toBe("26.8");
});
