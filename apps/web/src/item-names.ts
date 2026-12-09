import type { NameLookup } from "./deals";

/** DofusDB's public API: one item by its game id, names in every language. */
const DOFUSDB = "https://api.dofusdb.fr/items";

/** dofusdude's public API, the fallback when DofusDB can't be reached. */
const DOFUSDUDE = "https://api.dofusdu.de/dofus3/v1/fr/items";

/**
 * dofusdude files items by category, and an id alone doesn't say which, so
 * we try each, most likely first for the HDV.
 */
const CATEGORIES = ["resources", "consumables", "equipment", "quest", "cosmetics"];

/** Prefix of the names kept in `localStorage`, to look each up only once. */
const STORAGE_PREFIX = "item-name:";

/** The value of `key` in `body`, if `body` is an object that has it. */
function field(body: unknown, key: string): unknown {
  return typeof body === "object" && body !== null && key in body
    ? (body as Record<string, unknown>)[key]
    : undefined;
}

/** The French name in a DofusDB item: `{ name: { fr: "…" } }`. */
function readDofusdbName(body: unknown): string | null {
  const name = field(field(body, "name"), "fr");
  return typeof name === "string" ? name : null;
}

/** The name in a dofusdude item: `{ name: "…" }`. */
function readDofusdudeName(body: unknown): string | null {
  const name = field(body, "name");
  return typeof name === "string" ? name : null;
}

/**
 * Item names in French, from DofusDB, else dofusdude, remembered in
 * `storage` so each id is looked up only once.
 */
export function itemNames(
  fetcher: typeof fetch = fetch,
  storage: Storage | undefined = globalThis.localStorage,
): NameLookup {
  const pending = new Map<number, Promise<string | null>>();

  async function fromDofusdb(itemId: number): Promise<string | null> {
    try {
      const response = await fetcher(`${DOFUSDB}/${itemId}`);
      return response.ok ? readDofusdbName(await response.json()) : null;
    } catch {
      return null;
    }
  }

  async function fromDofusdude(itemId: number): Promise<string | null> {
    for (const category of CATEGORIES) {
      const response = await fetcher(`${DOFUSDUDE}/${category}/${itemId}`);
      if (response.ok) {
        return readDofusdudeName(await response.json());
      }
    }
    return null;
  }

  async function search(itemId: number): Promise<string | null> {
    const stored = storage?.getItem(`${STORAGE_PREFIX}${itemId}`);
    if (stored) {
      return stored;
    }
    const name = (await fromDofusdb(itemId)) ?? (await fromDofusdude(itemId));
    if (name !== null) {
      storage?.setItem(`${STORAGE_PREFIX}${itemId}`, name);
    }
    return name;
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
