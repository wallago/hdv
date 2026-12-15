import { fireEvent, render, screen } from "@testing-library/react";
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

test("refreshes when a page is pulled down far enough and let go", async () => {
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

  fireEvent.touchStart(page, { touches: [{ clientY: 100 }] });
  fireEvent.touchMove(page, { touches: [{ clientY: 150 }] });
  expect(screen.getByRole("status").textContent).toBe("Pull to refresh");
  fireEvent.touchEnd(page);
  expect(refreshed).toBe(0);

  fireEvent.touchStart(page, { touches: [{ clientY: 100 }] });
  fireEvent.touchMove(page, { touches: [{ clientY: 300 }] });
  expect(screen.getByRole("status").textContent).toBe("Release to refresh");
  fireEvent.touchEnd(page);
  expect(refreshed).toBe(1);
  expect(await screen.findByText("Buy list")).toBeTruthy();
});
