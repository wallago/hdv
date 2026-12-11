import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Pager } from "./Pager";

test("opens on the first page, and switches on a tab tap", () => {
  render(
    <Pager
      pages={[
        { title: "Invest", content: <p>Buy list</p> },
        { title: "Deals", content: <p>Every deal</p> },
      ]}
    />,
  );
  expect(screen.getByRole("tab", { name: "Invest", selected: true })).toBeTruthy();
  expect(screen.getByRole("tabpanel", { name: "Invest" }).textContent).toBe("Buy list");
  fireEvent.click(screen.getByRole("tab", { name: "Deals" }));
  expect(screen.getByRole("tab", { name: "Deals", selected: true })).toBeTruthy();
  expect(screen.getByRole("tab", { name: "Invest", selected: false })).toBeTruthy();
});
