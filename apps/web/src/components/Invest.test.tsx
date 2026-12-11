import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, expect, test } from "vitest";
import { deal, fakeBackend } from "../test-data";
import { Invest } from "./Invest";

const names = async () => null;

const deals = [
  deal(),
  deal({ item_id: 2, lot_size: 10, lot_price: 6_000, trend: "falling", week_change: -0.1 }),
];

beforeEach(() => localStorage.clear());

test("turns the budget into a buy list and the gain to expect", async () => {
  localStorage.setItem("hdv.budget", "200000");
  const backend = fakeBackend(deals);
  render(<Invest load={backend.deals} names={names} />);
  const list = await screen.findByRole("list", { name: "What to buy" });
  expect(within(list).getAllByRole("listitem")).toHaveLength(2);
  expect(screen.getByText("106 000")).toBeTruthy();
  expect(screen.getByText("+24 534")).toBeTruthy();
  expect(screen.getByText("Buy ×10 for 6 000")).toBeTruthy();
  expect(screen.getByText("risky")).toBeTruthy();
  expect(backend.calls).toEqual([0]);
});

test("fits the list to a smaller budget, and keeps it for next time", async () => {
  render(<Invest load={fakeBackend(deals).deals} names={names} />);
  await screen.findByRole("list", { name: "What to buy" });
  fireEvent.click(screen.getByRole("button", { name: "10k" }));
  expect(
    within(screen.getByRole("list", { name: "What to buy" })).getAllByRole("listitem"),
  ).toHaveLength(1);
  expect(screen.getByLabelText<HTMLInputElement>(/How many kamas/).value).toBe("10000");
  expect(localStorage.getItem("hdv.budget")).toBe("10000");
});

test("says when the budget buys nothing", async () => {
  render(<Invest load={fakeBackend(deals).deals} names={names} />);
  await screen.findByRole("list", { name: "What to buy" });
  fireEvent.change(screen.getByLabelText(/How many kamas/), { target: { value: "100" } });
  expect(screen.getByText(/Nothing to buy with 100 kamas/)).toBeTruthy();
});
