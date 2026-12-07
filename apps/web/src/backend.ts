import { createClient } from "@supabase/supabase-js";
import type { Backend, Deal } from "./deals";

/**
 * The `kamas` Supabase project. The publishable key is meant to ship in the
 * page: row level security only lets the owner's account read prices.
 */
const SUPABASE_URL = "https://kphqqjsdrjmjnpkhjoih.supabase.co";
const SUPABASE_KEY = "sb_publishable_bkgIBJa9Vi7zblC8ks3XzQ_qq6CaXAa";

/** How many deals to show at most. */
const LIMIT = 100;

/** The real backend: Supabase Auth and the `deals` view. */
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
    async deals(minMargin) {
      const { data, error } = await client
        .from("deals")
        .select("*")
        .gte("margin", minMargin)
        .order("profit", { ascending: false })
        .limit(LIMIT)
        .overrideTypes<Deal[], { merge: false }>();
      if (error !== null) {
        throw new Error(error.message);
      }
      return data;
    },
  };
}
