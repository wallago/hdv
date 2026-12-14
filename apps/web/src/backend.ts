import { createClient } from "@supabase/supabase-js";
import type { Backend, Move } from "./moves";

/**
 * The `kamas` Supabase project. The publishable key is meant to ship in the
 * page: row level security only lets the owner's account read prices.
 */
const SUPABASE_URL = "https://kphqqjsdrjmjnpkhjoih.supabase.co";
const SUPABASE_KEY = "sb_publishable_bkgIBJa9Vi7zblC8ks3XzQ_qq6CaXAa";

/** The real backend: Supabase Auth and the `moves` function. */
export function supabaseBackend(): Backend {
  const client = createClient(SUPABASE_URL, SUPABASE_KEY);
  return {
    async signedIn() {
      const { data } = await client.auth.getSession();
      return data.session !== null;
    },
    onAuthChange(listener) {
      const { data } = client.auth.onAuthStateChange((_event, session) => {
        listener(session !== null);
      });
      return () => data.subscription.unsubscribe();
    },
    async signIn(email, password) {
      const { error } = await client.auth.signInWithPassword({ email, password });
      return error === null ? null : error.message;
    },
    async signOut() {
      await client.auth.signOut();
    },
    async moves(budget, strategy, maxHours) {
      const { data, error } = await client.rpc("moves", {
        budget: Math.round(budget),
        strategy,
        max_hours: maxHours,
      });
      if (error !== null) {
        throw new Error(error.message);
      }
      return (data ?? []) as Move[];
    },
  };
}
