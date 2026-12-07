import type { NameLookup } from "./deals";

/** dofusdude's public API, which serves the game data by item id. */
const API = "https://api.dofusdu.de/dofus3/v1/fr/items";

/**
 * dofusdude files items by category, and an id alone doesn't say which, so
 * we try each, most likely first for the HDV.
 */
const CATEGORIES = ["resources", "consumables", "equipment", "quest", "cosmetics"];

/** Prefix of the names kept in `localStorage`, to look each up only once. */
const STORAGE_PREFIX = "item-name:";

/** The `name` of an item as dofusdude returns it. */
function readName(body: unknown): string | null {
  if (typeof body === "object" && body !== null && "name" in body) {
    const { name } = body;
    return typeof name === "string" ? name : null;
  }
  return null;
}

/**
 * Item names from dofusdude, in French, remembered in `storage` so each id
 * costs at most one search.
 */
export function dofusdudeNames(
  fetcher: typeof fetch = fetch,
  storage: Storage | undefined = globalThis.localStorage,
): NameLookup {
  const pending = new Map<number, Promise<string | null>>();

  async function search(itemId: number): Promise<string | null> {
    const stored = storage?.getItem(`${STORAGE_PREFIX}${itemId}`);
    if (stored) {
      return stored;
    }
    for (const category of CATEGORIES) {
      const response = await fetcher(`${API}/${category}/${itemId}`);
      if (response.ok) {
        const name = readName(await response.json());
        if (name !== null) {
          storage?.setItem(`${STORAGE_PREFIX}${itemId}`, name);
        }
        return name;
      }
    }
    return null;
  }

  return (itemId) => {
    let name = pending.get(itemId);
    if (name === undefined) {
      name = search(itemId).catch(() => null);
      pending.set(itemId, name);
    }
    return name;
  };
}
