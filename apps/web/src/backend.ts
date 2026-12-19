import { createClient } from "@supabase/supabase-js";
import type { Backend } from "./moves";

/**
 * The `kamas` Supabase project. The publishable key is meant to ship in the
 * page: row level security only lets the owner's account read prices.
 */
const SUPABASE_URL = "https://kphqqjsdrjmjnpkhjoih.supabase.co";
const SUPABASE_KEY = "sb_publishable_bkgIBJa9Vi7zblC8ks3XzQ_qq6CaXAa";

/** The real backend: Supabase Auth and current market listings. */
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
    async snapshot() {
      const { data, error } = await client.rpc("scan_market");
      if (error) throw new Error(error.message);
      return data;
    },
    async requestCheck(item_id) {
      const { error } = await client.from("price_requests").insert({ item_id });
      if (error && error.code !== "23505") throw new Error(error.message);
    },
  };
}
