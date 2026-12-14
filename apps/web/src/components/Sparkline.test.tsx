import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { points, Sparkline } from "./Sparkline";

test("scales the line to its box, highest price on top", () => {
  expect(points([100, 200, 150])).toBe("0.0,17.0 32.0,1.0 64.0,9.0");
  expect(points([5, 5])).toBe("0.0,17.0 64.0,17.0");
});

test("draws no line under two days", () => {
  render(<Sparkline prices={[1222]} />);
  expect(screen.queryByRole("img")).toBeNull();
});

test("names the first and last average", () => {
  render(<Sparkline prices={[1000, 1100, 1222]} />);
  expect(screen.getByRole("img", { name: "Average over 3 days, 1000 to 1222" })).toBeTruthy();
});
