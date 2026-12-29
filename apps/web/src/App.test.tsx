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
afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});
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
test("a refresh that finds the same prices still shows when it last checked", async () => {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 11, 29, 10, 54, 36) });
  const api = fake();
  const snapshot = await api.snapshot();
  api.snapshot = async () => snapshot;
  render(<App backend={api} names={names} />);
  expect(await screen.findByText(/Checked at 10:54:36 · newest price 10:54/)).toBeTruthy();
  vi.setSystemTime(new Date(2026, 11, 29, 10, 56, 42));
  const page = screen.getByRole("tabpanel", { name: "Crafts" });
  fireEvent.touchStart(page, { touches: [{ clientX: 200, clientY: 100 }] });
  fireEvent.touchMove(page, { touches: [{ clientX: 200, clientY: 300 }] });
  fireEvent.touchEnd(page, { touches: [] });
  expect(await screen.findByText(/Checked at 10:56:42 · newest price 10:54/)).toBeTruthy();
});
test("wallet replaces legacy budget and verified-only mode filters estimates", async () => {
  localStorage.setItem(
    "hdv.choice",
    JSON.stringify({ profile: { wallet: 500000, reserve: 100000 }, budget: 1 }),
  );
  const api = fake();
  render(<App backend={api} names={names} />);
  expect(await screen.findByText("400.000 K available")).toBeTruthy();
  expect(screen.queryByRole("tab", { name: "Verify" })).toBeNull();
  expect(screen.queryByLabelText("Kamas to invest")).toBeNull();
  expect(await screen.findByText("+290 K")).toBeTruthy();
  fireEvent.click(screen.getByLabelText(/Verified prices only/));
  expect(screen.queryByText("+290 K")).toBeNull();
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
  expect(screen.getByText("+1.170 K")).toBeTruthy();
  expect(fetcher).toHaveBeenCalledWith(expect.stringContaining("jobId=11"), expect.anything());
  app.unmount();
  render(<App backend={fake()} names={names} />);
  fireEvent.click(await screen.findByRole("button", { name: /Player settings/ }));
  expect((screen.getByLabelText("Character level") as HTMLInputElement).value).toBe("85");
  expect((screen.getByLabelText("Forgeron") as HTMLInputElement).value).toBe("7");
  expect(screen.getByText("450.000 K available")).toBeTruthy();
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
  expect(await screen.findByText("To check: sale price + buy price")).toBeTruthy();
  expect(screen.getAllByText(/Astrub · 2d old/)).toHaveLength(2);
  expect(screen.getByText("+405 K")).toBeTruthy();
  expect(screen.getByText(/Weekly average. Cheapest now is 536 K/)).toBeTruthy();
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
  expect(await screen.findByText("Warning")).toBeTruthy();
  expect(screen.getByText(/about 25 days/)).toBeTruthy();
  expect(screen.getByText(/2 bought per day/)).toBeTruthy();
  app.unmount();
  app = show(1000);
  expect(await screen.findByText("Fast")).toBeTruthy();
  app.unmount();
  show(null);
  expect(await screen.findByText(/Sale speed unknown/)).toBeTruthy();
});

test("a craft says whether the crafted item or a resource needs checking", async () => {
  localStorage.setItem(
    "hdv.choice",
    JSON.stringify({ profile: { wallet: 500000, reserve: 0, jobs: { Forgeron: 7 } } }),
  );
  const row = {
    resultId: 44,
    resultName: { fr: "Test sword" },
    resultLevel: 7,
    ingredientIds: [1, 2],
    quantities: [1, 1],
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => Response.json({ skip: 0, total: 1, data: [row] })),
  );
  const ago = (hours: number) => new Date(Date.now() - hours * 3600000).toISOString();
  const show = (sword: number, second: number) => {
    const local = [
      { item_id: 44, lot_size: 1, price: 1500, seen_at: ago(sword) },
      { item_id: 1, lot_size: 1, price: 100, seen_at: ago(1) },
      { item_id: 2, lot_size: 1, price: 100, seen_at: ago(second) },
    ];
    const checks = local.map(({ seen_at, ...lot }) => ({
      ...lot,
      source: "astrub" as const,
      recorded_at: seen_at,
    }));
    const api = fake();
    api.snapshot = async () => ({ local, checks, averages: [{ item_id: 44, price: 1500 }] });
    return render(<App backend={api} names={names} />);
  };
  let app = show(1, 14);
  expect(await screen.findByText("To check: 1 of 2 resources")).toBeTruthy();
  expect(screen.getByText("To check: over 6h old")).toBeTruthy();
  expect(screen.getAllByText("✓ Verified")).toHaveLength(2);
  app.unmount();
  app = show(14, 1);
  expect(await screen.findByText("To check: crafted item")).toBeTruthy();
  app.unmount();
  show(14, 14);
  expect(await screen.findByText("To check: crafted item + 1 of 2 resources")).toBeTruthy();
});

test("crafts can be narrowed to one profession", async () => {
  const jobs = { Forgeron: 7, Paysan: 7, Mineur: 7 };
  localStorage.setItem(
    "hdv.choice",
    JSON.stringify({ profile: { wallet: 500000, reserve: 0, jobs } }),
  );
  const row = (resultId: number, name: string, ingredient: number) => ({
    resultId,
    resultName: { fr: name },
    resultLevel: 7,
    ingredientIds: [ingredient],
    quantities: [1],
  });
  // Forgeron 11, Paysan 28; the bread's second recipe has no ingredient price.
  const rows: Record<string, unknown[]> = {
    11: [row(44, "Test sword", 1)],
    28: [row(45, "Test bread", 1), row(45, "Costly bread", 99)],
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      const data = rows[new URL(url).searchParams.get("jobId") ?? ""] ?? [];
      return Response.json({ skip: 0, total: data.length, data });
    }),
  );
  const api = fake();
  const snapshot = await api.snapshot();
  const seen_at = new Date(Date.now() - 1000).toISOString();
  api.snapshot = async () => ({
    ...snapshot,
    local: [...snapshot.local, { item_id: 45, lot_size: 1, price: 1200, seen_at }],
    averages: [...snapshot.averages, { item_id: 45, price: 1200 }],
  });
  render(<App backend={api} names={names} />);
  expect(await screen.findByRole("option", { name: "All · 2" })).toBeTruthy();
  expect(await screen.findByRole("option", { name: "Paysan · 1" })).toBeTruthy();
  const pick = (value: string) =>
    fireEvent.change(screen.getByLabelText("Profession"), { target: { value } });

  pick("Forgeron");
  expect(screen.getByText("Test sword")).toBeTruthy();
  expect(screen.queryByText("Test bread")).toBeNull();
  expect(screen.queryByText(/sale prices for 1 recipe/)).toBeNull();

  pick("Paysan");
  expect(screen.getByText("Test bread")).toBeTruthy();
  expect(screen.queryByText("Test sword")).toBeNull();
  expect(screen.getByText(/sale prices for 1 recipe/)).toBeTruthy();

  pick("Mineur");
  expect(screen.getByText(/No recipes to compare yet/)).toBeTruthy();

  pick("");
  expect(screen.getByText("Test sword")).toBeTruthy();
  expect(screen.getByText("Test bread")).toBeTruthy();
});

test("overview respects the capital limit including fees and avoids rare sales", async () => {
  localStorage.setItem("hdv.choice", JSON.stringify({ profile: { wallet: 500000 } }));
  const api = fake();
  const snapshot = await api.snapshot();
  const app = render(<App backend={api} names={names} />);
  expect(await screen.findByRole("tab", { name: "Overview", selected: true })).toBeTruthy();
  expect(await screen.findByText("+290 K net")).toBeTruthy();
  const cap = screen.getByLabelText("Wallet");
  fireEvent.change(cap, { target: { value: "509" } });
  expect(screen.queryByText("+290 K net")).toBeNull();
  fireEvent.change(cap, { target: { value: "510" } });
  expect(screen.getByText("+290 K net")).toBeTruthy();
  app.unmount();
  api.snapshot = async () => ({
    ...snapshot,
    averages: [{ item_id: 1, price: 80, sold_per_day: 0.5 }],
  });
  render(<App backend={api} names={names} />);
  expect(await screen.findByText("Forbidden")).toBeTruthy();
  expect(screen.queryByText("+290 K net")).toBeNull();
});

test("wallet edits sync across toolbar and profile while respecting reserve", async () => {
  localStorage.setItem(
    "hdv.choice",
    JSON.stringify({ profile: { wallet: 500000, reserve: 100000 } }),
  );
  render(<App backend={fake()} names={names} />);
  const bar = (await screen.findByLabelText("Wallet")) as HTMLInputElement;
  expect(bar.value).toBe("500.000");
  fireEvent.click(screen.getByRole("button", { name: /Player settings/ }));
  const field = screen.getByLabelText("Wallet (kamas)") as HTMLInputElement;
  fireEvent.change(bar, { target: { value: "650000" } });
  expect(field.value).toBe("650.000");
  expect(screen.getByText("550.000 K available")).toBeTruthy();
  fireEvent.change(field, { target: { value: "1.000.000" } });
  fireEvent.click(screen.getByText("Save profile"));
  expect(bar.value).toBe("1.000.000");
  expect(screen.getByText("900.000 K available")).toBeTruthy();
  expect(JSON.parse(localStorage.getItem("hdv.choice") ?? "{}").profile.wallet).toBe(1000000);
});
