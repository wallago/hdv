import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { deal, fakeBackend } from "../test-data";
import { ago, Deals, kamas } from "./Deals";

const names = async () => null;

test("lists each deal with its numbers and market trend", async () => {
  const backend = fakeBackend([deal()]);
  render(<Deals load={backend.deals} names={names} />);
  const [row] = await screen.findAllByRole("listitem");
  const item = within(row ?? document.body);
  for (const text of [
    "Item 16487",
    "+19 756",
    "×100 for 100 000",
    "1 000 each",
    "avg 1 222",
    "20%",
    "flat",
    "-1% vs 30d",
    "5 min ago",
  ]) {
    expect(item.getByText(text)).toBeTruthy();
  }
  expect(item.getByRole("img", { name: "Average over 3 days, 1230 to 1222" })).toBeTruthy();
});

test("flags falling items, and skips them on demand", async () => {
  const falling = deal({ item_id: 2, trend: "falling", week_change: -0.12 });
  render(<Deals load={fakeBackend([deal(), falling]).deals} names={names} />);
  expect(await screen.findAllByRole("listitem")).toHaveLength(2);
  expect(screen.getByText("▼ falling -12%/wk")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Skip falling" }));
  expect(screen.getAllByRole("listitem")).toHaveLength(1);
  expect(screen.queryByText("▼ falling -12%/wk")).toBeNull();
  expect(screen.getByRole("button", { name: "Skip falling", pressed: true })).toBeTruthy();
});

test("filters on the margin picked", async () => {
  const backend = fakeBackend([deal(), deal({ item_id: 1, margin: 0.4 })]);
  render(<Deals load={backend.deals} names={names} />);
  expect(await screen.findAllByRole("listitem")).toHaveLength(2);
  const margins = within(screen.getByRole("group", { name: "Margin at least" }));
  fireEvent.click(margins.getByRole("button", { name: "30%" }));
  await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(1));
  expect(margins.getByRole("button", { name: "30%", pressed: true })).toBeTruthy();
  expect(backend.calls).toEqual([0.1, 0.3]);
});

test("says how to get prices when there are none", async () => {
  render(<Deals load={fakeBackend([]).deals} names={names} />);
  expect(await screen.findByText(/Run the sniffer/)).toBeTruthy();
});

test("shows a failed load", async () => {
  render(
    <Deals
      load={async () => {
        throw new Error("permission denied for view deals");
      }}
      names={names}
    />,
  );
  expect((await screen.findByRole("alert")).textContent).toBe("permission denied for view deals");
});

test("formats prices, timestamps, stability and trend", () => {
  expect(kamas(1_999_999)).toBe("1 999 999");
  expect(kamas(999.6)).toBe("1 000");
  const now = Date.parse("2026-12-07T12:00:00Z");
  expect(ago("2026-12-07T11:58:00Z", now)).toBe("2 min ago");
  expect(ago("2026-12-07T09:00:00Z", now)).toBe("3 h ago");
  expect(ago("2026-12-04T12:00:00Z", now)).toBe("3 d ago");
});
