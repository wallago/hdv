import { expect, test } from "vitest";
import { itemNames } from "./item-names";

/** A fetch that knows a few items, and logs every URL. */
function fakeFetch(urls: string[]): typeof fetch {
  return async (input) => {
    const url = String(input);
    urls.push(url);
    if (url === "https://api.dofusdb.fr/items/16211") {
      return new Response(
        JSON.stringify({
          id: 16211,
          name: { en: "Damadrya's Exploding Bud", fr: "Bourgeon explosif de Damadrya" },
        }),
      );
    }
    if (url.endsWith("/consumables/2000")) {
      return new Response(JSON.stringify({ ankama_id: 2000, name: "Pain d'Amakna" }));
    }
    return new Response("not found", { status: 404 });
  };
}

test("reads the French name from DofusDB", async () => {
  const urls: string[] = [];
  const names = itemNames(fakeFetch(urls), undefined);
  expect(await names(16211)).toBe("Bourgeon explosif de Damadrya");
  expect(urls).toEqual(["https://api.dofusdb.fr/items/16211"]);
});

test("falls back to dofusdude, category by category", async () => {
  const urls: string[] = [];
  const names = itemNames(fakeFetch(urls), undefined);
  expect(await names(2000)).toBe("Pain d'Amakna");
  expect(urls.map((url) => url.split("/items/")[1])).toEqual([
    "2000",
    "resources/2000",
    "consumables/2000",
  ]);
});

test("falls back when DofusDB can't be reached", async () => {
  const failing: typeof fetch = async (input) => {
    if (String(input).includes("dofusdb")) {
      throw new TypeError("Failed to fetch");
    }
    return fakeFetch([])(input);
  };
  expect(await itemNames(failing, undefined)(2000)).toBe("Pain d'Amakna");
});

test("looks each id up once", async () => {
  localStorage.clear();
  const urls: string[] = [];
  const names = itemNames(fakeFetch(urls), localStorage);
  await names(16211);
  await names(16211);
  expect(urls).toHaveLength(1);
  // A new page load reads it back from storage, without the network.
  const later: string[] = [];
  expect(await itemNames(fakeFetch(later), localStorage)(16211)).toBe(
    "Bourgeon explosif de Damadrya",
  );
  expect(later).toEqual([]);
});

test("gives null for an unknown id", async () => {
  const names = itemNames(fakeFetch([]), undefined);
  expect(await names(1)).toBeNull();
});
