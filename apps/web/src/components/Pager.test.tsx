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
