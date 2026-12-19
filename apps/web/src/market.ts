import { assess, type Observation } from "./checks";
import type { Profile } from "./profile";

export interface Lot {
  item_id: number;
  seen_at: string;
  lot_size: number;
  price: number;
}
export interface Snapshot {
  local: Lot[];
  checks: Observation[];
}
export type Job = keyof Profile["jobs"];
export interface Recipe {
  id: number;
  name: string;
  job: Job;
  level: number;
  ingredients: { id: number; quantity: number }[];
}

// DofusDB job IDs, indexed by the French labels in player settings.
const jobs: Record<Job, number> = {
  Bûcheron: 2,
  Forgeron: 11,
  Sculpteur: 13,
  Cordonnier: 15,
  Bijoutier: 16,
  Mineur: 24,
  Alchimiste: 26,
  Tailleur: 27,
  Paysan: 28,
  Pêcheur: 36,
  Chasseur: 41,
  Forgemage: 44,
  Sculptemage: 48,
  Façonneur: 60,
  Cordomage: 62,
  Joaillomage: 63,
  Costumage: 64,
  Bricoleur: 65,
  Façomage: 74,
  Parchomage: 75,
  Bestiologue: 78,
  Éleveur: 79,
};

export async function catalogue(job: Job, level: number, signal: AbortSignal): Promise<Recipe[]> {
  const result: Recipe[] = [];
  const params = new URLSearchParams({
    jobId: String(jobs[job]),
    "resultLevel[$lte]": String(level),
    $limit: "50",
    "$sort[resultId]": "1",
  });
  for (const key of ["resultId", "resultLevel", "ingredientIds", "quantities", "resultName"])
    params.append("$select[]", key);
  let skip = 0;
  do {
    params.set("$skip", String(skip));
    const response = await fetch(`https://api.dofusdb.fr/recipes?${params}`, { signal });
    if (!response.ok) throw new Error("Recipes unavailable");
    const page = await response.json();
    if (!Array.isArray(page.data) || !Number.isSafeInteger(page.total) || page.skip !== skip)
      throw new Error("Invalid catalogue");
    for (const row of page.data) {
      if (
        !Number.isSafeInteger(row.resultId) ||
        !Number.isInteger(row.resultLevel) ||
        row.resultLevel > level ||
        !Array.isArray(row.ingredientIds) ||
        !row.ingredientIds.length ||
        row.ingredientIds.length !== row.quantities?.length
      )
        continue;
      const ingredients = row.ingredientIds.map((id: number, i: number) => ({
        id,
        quantity: row.quantities[i],
      }));
      if (
        !ingredients.every(
          ({ id, quantity }: { id: number; quantity: number }) =>
            Number.isSafeInteger(id) && id > 0 && Number.isSafeInteger(quantity) && quantity > 0,
        )
      )
        continue;
      result.push({
        id: row.resultId,
        name: row.resultName.fr,
        job,
        level: row.resultLevel,
        ingredients,
      });
    }
    skip += page.data.length;
    if (skip >= page.total) return result;
    if (!page.data.length) throw new Error("Incomplete catalogue");
  } while (!signal.aborted);
  throw new Error("Cancelled");
}

export function evidence(snapshot: Snapshot, now: number) {
  const index = new Map(
    snapshot.checks.map((row) => [`${row.item_id}/${row.lot_size}/${row.source}`, row]),
  );
  return snapshot.local.map((lot) => {
    const key = `${lot.item_id}/${lot.lot_size}/`;
    const remote = index.get(`${key}astrub`);
    const manual = index.get(`${key}manual`);
    const status = assess({ seen_at: lot.seen_at, lot_price: lot.price }, remote, manual, now);
    const age = now - Date.parse(lot.seen_at);
    const usable =
      age >= 0 &&
      age < 21600000 &&
      lot.price > 0 &&
      (!manual || Date.parse(manual.recorded_at ?? "") < Date.parse(lot.seen_at));
    return { ...lot, status, usable, manual, remote };
  });
}
export type Offer = ReturnType<typeof evidence>[number];
interface Buy {
  offer: Offer;
  count: number;
}
interface Basket {
  cost: number;
  buys: Buy[];
}
export interface Deal extends Basket {
  sale: Offer;
  listings: number;
  fee: number;
  profit: number;
  roi: number;
  verified: boolean;
  recipe?: Recipe;
}

// With decimal pack sizes, ten smaller packs can replace a larger pack.
// Try both rounding up and filling the remainder with smaller packs.
export function buy(offers: Offer[], quantity: number): Basket | null {
  const sorted = [...offers].sort((a, b) => a.lot_size - b.lot_size);
  function fill(n: number, end: number): Basket | null {
    if (n === 0) return { cost: 0, buys: [] };
    const offer = sorted[end];
    if (!offer) return null;
    const count = Math.ceil(n / offer.lot_size);
    let best: Basket = { cost: count * offer.price, buys: [{ offer, count }] };
    const smaller = fill(n, end - 1);
    if (smaller && smaller.cost <= best.cost) best = smaller;
    const whole = Math.floor(n / offer.lot_size);
    if (whole > 0 && whole < count) {
      const rest = fill(n % offer.lot_size, end - 1);
      const cost = whole * offer.price + (rest?.cost ?? 0);
      if (rest && cost < best.cost) best = { cost, buys: [{ offer, count: whole }, ...rest.buys] };
    }
    return best;
  }
  return fill(quantity, sorted.length - 1);
}

export function calculate(
  offers: Offer[],
  recipes: Recipe[],
  profile: Profile,
  budget: number,
  includeLocal: boolean,
) {
  const byItem = new Map<number, Offer[]>();
  for (const row of offers) {
    if (!row.usable || (!includeLocal && row.status !== "Verified")) continue;
    const group = byItem.get(row.item_id) ?? [];
    group.push(row);
    byItem.set(row.item_id, group);
  }
  const crafts: Deal[] = [],
    splits: Deal[] = [];
  const missing = new Map<number, number>();
  function add(basket: Basket, sale: Offer, listings: number, recipe?: Recipe) {
    const fee = Math.floor(sale.price / 50) * listings;
    const profit = sale.price * listings - fee - basket.cost;
    if (profit <= 0 || basket.cost + fee > budget || !Number.isSafeInteger(profit)) return;
    const verified =
      sale.status === "Verified" && basket.buys.every((b) => b.offer.status === "Verified");
    const deal = { ...basket, sale, listings, fee, profit, verified, roi: profit / basket.cost };
    if (recipe) crafts.push({ ...deal, recipe });
    else splits.push(deal);
  }
  for (const group of byItem.values()) {
    for (const offer of group)
      for (const sale of group) {
        if (sale.lot_size < offer.lot_size)
          add(
            { cost: offer.price, buys: [{ offer, count: 1 }] },
            sale,
            offer.lot_size / sale.lot_size,
          );
      }
  }
  for (const recipe of recipes) {
    if ((profile.jobs[recipe.job] ?? 0) < recipe.level) continue;
    const sale = byItem.get(recipe.id)?.find((row) => row.lot_size === 1);
    const basket: Basket = { buys: [], cost: 0 };
    const absent = new Set<number>();
    if (!sale) absent.add(recipe.id);
    for (const { id, quantity } of recipe.ingredients) {
      const part = buy(byItem.get(id) ?? [], quantity);
      if (part) {
        basket.cost += part.cost;
        basket.buys.push(...part.buys);
      } else absent.add(id);
    }
    if (!absent.size && sale) add(basket, sale, 1, recipe);
    for (const id of absent) missing.set(id, (missing.get(id) ?? 0) + 1);
  }
  const rank = (a: Deal, b: Deal) => b.profit - a.profit || b.roi - a.roi;
  return {
    crafts: crafts.sort(rank),
    splits: splits.sort(rank),
    missing: [...missing].sort((a, b) => b[1] - a[1]),
  };
}
