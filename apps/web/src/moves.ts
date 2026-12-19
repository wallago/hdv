import type { Snapshot } from "./market";
export interface Backend {
  snapshot(): Promise<Snapshot>;
  requestCheck(id: number): Promise<void>;
  /** Whether someone is signed in right now. */
  signedIn(): Promise<boolean>;
  /** Calls `listener` on each sign-in and sign-out; returns how to stop. */
  onAuthChange(listener: (signedIn: boolean) => void): () => void;
  /** Signs in; resolves to an error message, or `null` on success. */
  signIn(email: string, password: string): Promise<string | null>;
  /** Signs out. */
  signOut(): Promise<void>;
}
/** Looks an item's name up by id; resolves to `null` when unknown. */
export type NameLookup = (itemId: number) => Promise<string | null>;

/** Kamas the way the game writes them: `1 234 567`. */
export function kamas(value: number): string {
  return Math.round(value)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/g, " ");
}
