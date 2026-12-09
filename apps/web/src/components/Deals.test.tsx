import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { deal, fakeBackend } from "../test-data";
import { ago, Deals, kamas, stability, trend } from "./Deals";

const names = async () => null;

test("lists each deal with its numbers and market trend", async () => {
  const backend = fakeBackend([deal()]);
  render(<Deals load={backend.deals} names={names} />);
  const rows = await screen.findAllByRole("row");
  const cells = within(rows[1] ?? document.body)
    .getAllByRole("cell")
    .map((cell) => cell.textContent);
  expect(cells).toEqual([
    "Item 16487",
    "×100",
    "100 000",
    "1 000",
    "1 222",
    "19 756",
    "20%",
    "rising 8%",
    "steady",
    "5 min ago",
  ]);
});

test("filters on the margin picked", async () => {
  const backend = fakeBackend([deal(), deal({ item_id: 1, margin: 0.4 })]);
  render(<Deals load={backend.deals} names={names} />);
  expect(await screen.findAllByRole("row")).toHaveLength(3);
  fireEvent.change(screen.getByLabelText("Margin at least"), { target: { value: "0.3" } });
  await waitFor(() => expect(screen.getAllByRole("row")).toHaveLength(2));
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
  expect(stability(deal({ average_days: 1 }))).toBe("new");
  expect(stability(deal({ average_spread: 0.12 }))).toBe("moves ±12%");
  expect(trend(deal({ trend: null }))).toBe("not enough history");
  expect(trend(deal({ trend: -0.12 }))).toBe("falling 12%");
  expect(trend(deal({ trend: 0.01 }))).toBe("flat");
});
