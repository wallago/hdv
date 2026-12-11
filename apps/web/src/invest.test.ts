import { expect, test } from "vitest";
import { plan, resalePrice, toPick } from "./invest";
import { deal } from "./test-data";

test("expects a falling item to resell a week lower, and a rising one at its average", () => {
  expect(resalePrice(deal({ trend: "falling", week_change: -0.1 }))).toBeCloseTo(1099.8);
  expect(resalePrice(deal({ trend: "rising", week_change: 0.2 }))).toBe(1222);
  expect(toPick(deal()).gain).toBe(19_756);
  expect(toPick(deal({ trend: "volatile" })).safe).toBe(false);
});

test("fills the budget with the best lots, one per item", () => {
  const deals = [
    deal({ item_id: 1, lot_price: 100_000 }),
    deal({ item_id: 1, lot_size: 10, lot_price: 9_000 }),
    deal({ item_id: 2, lot_size: 10, lot_price: 6_000 }),
    deal({ item_id: 3, lot_size: 10, lot_price: 8_000, trend: "volatile" }),
    deal({ item_id: 4, lot_size: 10, lot_price: 20_000 }),
  ];
  const { picks, spent, gain } = plan(deals, 20_000);
  expect(picks.map((pick) => pick.deal.item_id)).toEqual([2, 1]);
  expect(spent).toBe(15_000);
  expect(gain).toBe(Math.round(1222 * 10 * 0.98 - 6000) + Math.round(1222 * 10 * 0.98 - 9000));
});

test("buys nothing without a budget", () => {
  expect(plan([deal()], 0).picks).toEqual([]);
});
