import { expect, test } from "vitest";
import { dofusdudeNames } from "./item-names";

/** A fetch that knows one item, in one category, and logs every URL. */
function fakeFetch(urls: string[]): typeof fetch {
  return async (input) => {
    const url = String(input);
    urls.push(url);
    if (url.endsWith("/consumables/2000")) {
      return new Response(JSON.stringify({ ankama_id: 2000, name: "Pain d'Amakna" }));
    }
    return new Response("not found", { status: 404 });
  };
}

test("tries each category until the item is found", async () => {
  const urls: string[] = [];
  const names = dofusdudeNames(fakeFetch(urls), undefined);
  expect(await names(2000)).toBe("Pain d'Amakna");
  expect(urls.map((url) => url.split("/items/")[1])).toEqual([
    "resources/2000",
    "consumables/2000",
  ]);
});

test("looks each id up once", async () => {
  localStorage.clear();
  const urls: string[] = [];
  const names = dofusdudeNames(fakeFetch(urls), localStorage);
  await names(2000);
  await names(2000);
  expect(urls).toHaveLength(2);
  // A new page load reads it back from storage, without the network.
  const later: string[] = [];
  expect(await dofusdudeNames(fakeFetch(later), localStorage)(2000)).toBe("Pain d'Amakna");
  expect(later).toEqual([]);
});

test("gives null for an unknown id", async () => {
  const names = dofusdudeNames(fakeFetch([]), undefined);
  expect(await names(1)).toBeNull();
});
