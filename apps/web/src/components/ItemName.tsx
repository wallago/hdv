import { useEffect, useState } from "react";
import type { NameLookup } from "../deals";

/** An item's name, or its id until (or unless) the name is found. */
export function ItemName({ itemId, lookup }: { itemId: number; lookup: NameLookup }) {
  const [name, setName] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    setName(null);
    lookup(itemId).then((found) => {
      if (current) {
        setName(found);
      }
    });
    return () => {
      current = false;
    };
  }, [itemId, lookup]);

  return <>{name ?? `Item ${itemId}`}</>;
}
