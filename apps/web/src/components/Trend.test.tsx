import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { deal } from "../test-data";
import { points, Sparkline, signed, trendLabel } from "./Trend";

test("says where the average is heading", () => {
  expect(trendLabel(deal({ trend: "rising", week_change: 0.083 }))).toBe("▲ rising +8%/wk");
  expect(trendLabel(deal({ trend: "falling", week_change: -0.12 }))).toBe("▼ falling -12%/wk");
  expect(trendLabel(deal({ trend: "volatile", volatility: 0.184 }))).toBe("volatile ±18%");
  expect(trendLabel(deal({ trend: "flat" }))).toBe("flat");
  expect(trendLabel(deal({ trend: "new" }))).toBe("new");
  expect(trendLabel(deal({ trend: null }))).toBe("new");
  expect(signed(0)).toBe("0%");
});

test("scales the line to its box, highest price on top", () => {
  expect(points([100, 200, 150])).toBe("0.0,17.0 32.0,1.0 64.0,9.0");
  expect(points([5, 5])).toBe("0.0,17.0 64.0,17.0");
});

test("draws no line under two days", () => {
  render(<Sparkline fields={deal({ history: [1222] })} />);
  expect(screen.queryByRole("img")).toBeNull();
});
