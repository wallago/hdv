import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import type { Backend } from "./moves";

const names = async (id: number) => `Item ${id}`;
function fake(signed = true): Backend {
  let listener = (flag: boolean) => {
    signed = flag;
  };
  return {
    signedIn: async () => signed,
    onAuthChange(fn) {
      listener = fn;
      return () => {};
    },
    async signIn() {
      listener(true);
      return null;
    },
    async signOut() {
      listener(false);
    },
    snapshot: async () => {
      const seen_at = new Date(Date.now() - 1000).toISOString();
      return {
        local: [
          { item_id: 1, lot_size: 1, price: 100, seen_at },
          { item_id: 1, lot_size: 10, price: 500, seen_at },
          { item_id: 44, lot_size: 1, price: 1500, seen_at },
        ],
        checks: [],
      };
    },
    requestCheck: vi.fn(async () => {}),
  };
}
beforeEach(() => localStorage.clear());
afterEach(() => vi.unstubAllGlobals());
test("sign-in, current listings and sign-out", async () => {
  render(<App backend={fake(false)} names={names} />);
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "me@example.com" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "test" } });
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByRole("tab", { name: "Crafts" })).toBeTruthy();
  expect(screen.queryByText("Best move")).toBeNull();
  fireEvent.click(screen.getByText("Sign out"));
  expect(await screen.findByLabelText("Email")).toBeTruthy();
});
test("unverified splits require opt-in and queue a check", async () => {
  const api = fake();
  render(<App backend={api} names={names} />);
  fireEvent.click(await screen.findByText("Verify"));
  fireEvent.click((await screen.findAllByText("Check Astrub"))[0] as HTMLElement);
  expect(await screen.findByText(/Queued/)).toBeTruthy();
  expect(api.requestCheck).toHaveBeenCalledWith(1);
  expect(screen.queryByText("+480 K")).toBeNull();
  fireEvent.click(screen.getByLabelText(/Include unverified/));
  expect(await screen.findByText("+480 K")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Kamas to invest"), { target: { value: "0" } });
  expect(screen.queryByText("+480 K")).toBeNull();
});
test("loads recipes for saved profession, respects wallet reserve and persists levels", async () => {
  const fetcher = vi.fn(async () =>
    Response.json({
      skip: 0,
      total: 1,
      data: [
        {
          resultId: 44,
          resultName: { fr: "Test sword" },
          resultLevel: 7,
          ingredientIds: [1],
          quantities: [3],
        },
      ],
    }),
  );
  vi.stubGlobal("fetch", fetcher);
  const app = render(<App backend={fake()} names={names} />);
  fireEvent.click(await screen.findByRole("button", { name: /Player settings/ }));
  for (const [label, value] of [
    ["Wallet (kamas)", "500000"],
    ["Keep aside", "50000"],
    ["Character level", "85"],
    ["Forgeron", "7"],
  ] as const) {
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  }
  fireEvent.click(screen.getByText("Save profile"));
  fireEvent.click(screen.getByLabelText(/Include unverified/));
  expect(await screen.findByText("Test sword")).toBeTruthy();
  expect(screen.getByText("+1 170 K")).toBeTruthy();
  expect(fetcher).toHaveBeenCalledWith(expect.stringContaining("jobId=11"), expect.anything());
  app.unmount();
  render(<App backend={fake()} names={names} />);
  fireEvent.click(await screen.findByRole("button", { name: /Player settings/ }));
  expect((screen.getByLabelText("Character level") as HTMLInputElement).value).toBe("85");
  expect((screen.getByLabelText("Forgeron") as HTMLInputElement).value).toBe("7");
  expect(screen.getByText(/450 000 K/)).toBeTruthy();
});
