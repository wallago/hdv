import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { fakeBackend, trend } from "../test-data";
import { Movers } from "./Movers";

const names = async () => null;

const trends = [
  trend(),
  trend({ item_id: 2, trend: "falling", week_change: -0.2, month_change: -0.3 }),
];

test("lists the rising items first, then the falling ones on demand", async () => {
  const backend = fakeBackend([], true, trends);
  render(<Movers load={backend.movers} names={names} />);
  const list = await screen.findByRole("list", { name: "Market movers" });
  const [row] = within(list).getAllByRole("listitem");
  const item = within(row ?? document.body);
  for (const text of ["Item 16487", "▲ rising +8%/wk", "avg 1 222", "+12% vs 30d", "21 days"]) {
    expect(item.getByText(text)).toBeTruthy();
  }

  fireEvent.click(screen.getByRole("button", { name: "Falling" }));
  expect(await screen.findByText("▼ falling -20%/wk")).toBeTruthy();
  await waitFor(() => expect(screen.queryByText("Item 16487")).toBeNull());
  expect(backend.directions).toEqual(["rising", "falling"]);
});

test("says how to get trends when there are none", async () => {
  render(<Movers load={fakeBackend([]).movers} names={names} />);
  expect(await screen.findByText(/five days of averages/)).toBeTruthy();
});
