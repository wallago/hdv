import { expect, test } from "vitest";
import { ago, duration, kamas, plan } from "./moves";
import { move } from "./test-data";

test("spends the budget on the best moves first, cutting the last one down", () => {
  const first = move({ item_id: 1, lots: 2, lot_price: 100_000, profit: 40_000, sell_hours: 20 });
  const second = move({ item_id: 2, lots: 4, lot_price: 25_000, profit: 8000, sell_hours: 10 });
  const result = plan([first, second], 250_000);
  expect(result.steps.map((step) => [step.move.item_id, step.lots, step.profit])).toEqual([
    [1, 2, 40_000],
    [2, 2, 4000],
  ]);
  expect(result.invest).toBe(250_000);
  expect(result.profit).toBe(44_000);
  expect(result.hours).toBe(20);
});

test("leaves out moves too slow or too unsure", () => {
  const slow = move({ item_id: 1, fits: false });
  const unsure = move({ item_id: 2, confidence: 0.2 });
  const good = move({ item_id: 3 });
  expect(plan([slow, unsure, good], 1_000_000).steps.map((step) => step.move.item_id)).toEqual([3]);
});

test("skips what the budget can't buy one lot of", () => {
  expect(plan([move({ lot_price: 100_000 })], 50_000).steps).toEqual([]);
});

test("writes kamas, durations and ages the game's way", () => {
  expect(kamas(1234567)).toBe("1 234 567");
  expect(duration(0.5)).toBe("30 min");
  expect(duration(5.4)).toBe("5 h");
  expect(duration(72)).toBe("3 d");
  expect(duration(null)).toBe("?");
  expect(ago("2026-12-14T08:00:00Z", Date.parse("2026-12-14T10:00:00Z"))).toBe("2 h ago");
});
