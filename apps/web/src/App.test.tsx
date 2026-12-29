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
        averages: [
          { item_id: 1, price: 80 },
          { item_id: 44, price: 1500 },
        ],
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
test("wallet replaces legacy budget and verified-only mode filters estimates", async () => {
  localStorage.setItem(
    "hdv.choice",
    JSON.stringify({ profile: { wallet: 500000, reserve: 100000 }, budget: 1 }),
  );
  const api = fake();
  render(<App backend={api} names={names} />);
  fireEvent.click(await screen.findByText("Verify"));
  fireEvent.click((await screen.findAllByText("Check Astrub"))[0] as HTMLElement);
  expect(await screen.findByText(/Queued/)).toBeTruthy();
  expect(api.requestCheck).toHaveBeenCalledWith(1);
  expect(screen.getByText(/400 000 K/)).toBeTruthy();
  expect(screen.queryByLabelText("Kamas to invest")).toBeNull();
  expect(await screen.findByText("+480 K")).toBeTruthy();
  fireEvent.click(screen.getByLabelText(/Verified prices only/));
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

test("Astrub-only estimates identify older prices and explain filtered results", async () => {
  localStorage.setItem(
    "hdv.choice",
    JSON.stringify({ profile: { wallet: 500000, reserve: 100000 } }),
  );
  const api = fake();
  const recorded_at = new Date(Date.now() - 2 * 86400000).toISOString();
  api.snapshot = async () => ({
    local: [],
    checks: [1, 10].map((lot_size) => ({
      source: "astrub",
      item_id: 747,
      lot_size,
      price: lot_size === 1 ? 536 : 4495,
      recorded_at,
    })),
    averages: [{ item_id: 747, price: 500 }],
  });
  render(<App backend={api} names={names} />);
  fireEvent.click(await screen.findByText("Split lots"));
  expect(await screen.findByText(/1–7 days old/)).toBeTruthy();
  expect(screen.getByText(/Sale · Astrub · 2d old/)).toBeTruthy();
  expect(screen.getByText("+765 K")).toBeTruthy();
  fireEvent.click(screen.getByLabelText(/Verified prices only/));
  expect(await screen.findByText(/No usable prices/)).toBeTruthy();
});

test("each option says how fast it sells", async () => {
  localStorage.setItem("hdv.choice", JSON.stringify({ profile: { wallet: 500000, reserve: 0 } }));
  const api = fake();
  const { local, checks } = await api.snapshot();
  const show = (sold_per_day: number | null) => {
    api.snapshot = async () => ({
      local,
      checks,
      averages: [{ item_id: 1, price: 80, sold_per_day }],
    });
    return render(<App backend={api} names={names} />);
  };
  let app = show(2);
  expect(await screen.findByText("Slow to sell")).toBeTruthy();
  expect(screen.getByText(/about 25 days/)).toBeTruthy();
  expect(screen.getByText(/2 bought per day/)).toBeTruthy();
  app.unmount();
  app = show(1000);
  expect(await screen.findByText("Sells fast")).toBeTruthy();
  app.unmount();
  show(null);
  expect(await screen.findByText(/Sale speed unknown/)).toBeTruthy();
});
