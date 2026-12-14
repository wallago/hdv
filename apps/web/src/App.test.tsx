import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, expect, test } from "vitest";
import { App } from "./App";
import { fakeBackend, move } from "./test-data";

const names = async (itemId: number) => (itemId === 16487 ? "Bois Vermoulu" : null);

beforeEach(() => {
  globalThis.localStorage?.clear();
});

/** Signs in through the form. */
async function signIn() {
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "me@example.com" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "secret" } });
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
}

test("asks to sign in first", async () => {
  render(<App backend={fakeBackend([move()])} names={names} />);
  expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("HDV moves");
  expect(await screen.findByRole("button", { name: "Sign in" })).toBeTruthy();
  expect(screen.queryByRole("list", { name: "Best moves" })).toBeNull();
});

test("shows the best move once signed in, and hides it on sign out", async () => {
  render(<App backend={fakeBackend([move()])} names={names} />);
  await signIn();
  expect(await screen.findByRole("tab", { name: "Best move", selected: true })).toBeTruthy();
  const best = await screen.findByRole("list", { name: "Best moves" });
  expect(await within(best).findByText("Bois Vermoulu")).toBeTruthy();
  expect(within(best).getByText("Buy 1 × 100 for 100 000")).toBeTruthy();
  expect(within(best).getByText("+19 756")).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
  expect(await screen.findByRole("button", { name: "Sign in" })).toBeTruthy();
  expect(screen.queryByRole("list", { name: "Best moves" })).toBeNull();
});

test("asks for the moves again when the budget or strategy changes", async () => {
  const backend = fakeBackend([move()], true);
  render(<App backend={backend} names={names} />);
  await screen.findByRole("list", { name: "Best moves" });
  fireEvent.click(screen.getByRole("button", { name: "500 000 kamas" }));
  fireEvent.click(screen.getByRole("button", { name: "Max profit" }));
  expect(backend.calls).toEqual([
    [100_000, "fast", 24],
    [500_000, "fast", 24],
    [500_000, "max", 24],
  ]);
});

test("lists every move, slow and unsure ones on demand", async () => {
  const slow = move({ item_id: 7, fits: false });
  render(<App backend={fakeBackend([move(), slow], true)} names={names} />);
  fireEvent.click(await screen.findByRole("tab", { name: "All moves" }));
  const all = await screen.findByRole("list", { name: "All moves" });
  expect(within(all).getAllByRole("listitem")).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "Show slow and unsure (1)" }));
  expect(
    within(screen.getByRole("list", { name: "All moves" })).getAllByRole("listitem"),
  ).toHaveLength(2);
  expect(screen.getByText("slower than your limit")).toBeTruthy();
});

test("says when nothing can be trusted yet", async () => {
  render(<App backend={fakeBackend([move({ confidence: 0.1 })], true)} names={names} />);
  expect(await screen.findByText(/No move to trust with 100 000 kamas yet/)).toBeTruthy();
});
