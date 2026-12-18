import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { Pager } from "./Pager";

test("opens on the first page, and switches on a tab tap", () => {
  render(
    <Pager
      pages={[
        { title: "Best move", content: <p>Buy list</p> },
        { title: "All moves", content: <p>Every move</p> },
      ]}
    />,
  );
  expect(screen.getByRole("tab", { name: "Best move", selected: true })).toBeTruthy();
  expect(screen.getByRole("tabpanel", { name: "Best move" }).textContent).toBe("Buy list");
  fireEvent.click(screen.getByRole("tab", { name: "All moves" }));
  expect(screen.getByRole("tab", { name: "All moves", selected: true })).toBeTruthy();
  expect(screen.getByRole("tab", { name: "Best move", selected: false })).toBeTruthy();
});

/** A finger going from (x, y) to (x + dx, y + dy) on `target`, then lifted. */
function drag(target: HTMLElement, x: number, y: number, dx: number, dy: number) {
  fireEvent.touchStart(target, { touches: [{ clientX: x, clientY: y }] });
  for (let step = 1; step <= 4; step += 1) {
    fireEvent.touchMove(target, {
      touches: [{ clientX: x + (dx * step) / 4, clientY: y + (dy * step) / 4 }],
    });
  }
  fireEvent.touchEnd(target, { touches: [] });
}

test("refreshes on a long pull down from the top of a page", async () => {
  let refreshed = 0;
  render(
    <Pager
      onRefresh={async () => {
        refreshed += 1;
      }}
      pages={[{ title: "Best move", content: <p>Buy list</p> }]}
    />,
  );
  drag(screen.getByRole("tabpanel", { name: "Best move" }), 200, 100, 0, 200);
  expect(refreshed).toBe(1);
  expect(screen.getByText("Refreshing…")).toBeTruthy();
  await waitFor(() => expect(screen.queryByText("Refreshing…")).toBeNull());
});

test("leaves a short pull, a scroll up and a sideways swipe alone", () => {
  let refreshed = 0;
  render(
    <Pager
      onRefresh={async () => {
        refreshed += 1;
      }}
      pages={[{ title: "Best move", content: <p>Buy list</p> }]}
    />,
  );
  const page = screen.getByRole("tabpanel", { name: "Best move" });
  drag(page, 200, 100, 0, 60);
  drag(page, 200, 400, 0, -250);
  drag(page, 300, 200, -200, 40);
  expect(refreshed).toBe(0);
});
