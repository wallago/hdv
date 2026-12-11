import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { App } from "./App";
import { deal, fakeBackend } from "./test-data";

const names = async (itemId: number) => (itemId === 16487 ? "Bois Vermoulu" : null);

test("asks to sign in first", async () => {
  render(<App backend={fakeBackend([deal()])} names={names} />);
  expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("HDV deals");
  expect(await screen.findByRole("button", { name: "Sign in" })).toBeTruthy();
  expect(screen.queryByRole("list", { name: "Deals" })).toBeNull();
});

test("shows the deals once signed in, and hides them on sign out", async () => {
  render(<App backend={fakeBackend([deal()])} names={names} />);
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "me@example.com" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "secret" } });
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByRole("tab", { name: "Invest", selected: true })).toBeTruthy();
  expect((await screen.findAllByText("Bois Vermoulu")).length).toBeGreaterThan(0);
  expect(screen.getByRole("list", { name: "What to buy" })).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
  expect(await screen.findByRole("button", { name: "Sign in" })).toBeTruthy();
  expect(screen.queryByRole("list", { name: "Deals" })).toBeNull();
});
