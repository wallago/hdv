# Draconiros · scan once, compare listings

[How scanning, verification and profit calculations work](behavior.md)

## One-time setup

Use one Draconiros database. Existing sniffer lots have no server ID. Apply the
[price checks migration](../supabase/migrations/20261218170000_price_checks.sql)
and then [scan market](../supabase/migrations/20261218180000_scan_market.sql).
Skip migrations already applied. Sign in with an account in private.owners.

On Linux, point the [sniffer config](../apps/sniffer/config.example.toml) at the
phone's Supabase project. Use a user-readable key file. The database secret
stays on Linux. With the HDV NixOS module imported, enable the session and rebuild.

```nix
programs.hdv.session = true;
```

## Run

```sh
hdv-session
```

Open Dofus and display the HDV list first. In Zellij the Rust launcher creates a tab.
Outside Zellij it opens or attaches to the session. Press Enter to start. Niri
focuses Dofus on its own output. Switching away interrupts scanning. Press Enter
again in the pane to retry. Use `hdv-session DP-2` to restrict the output or
`hdv-session --window-id 42` with an ID from `hdv-scan --list-windows`.
To skip Zellij, run `hdv-sniffer --scan-output auto -v`.

1. The Rust sniffer opens capture and starts hdv-scan once the filter is ready.
2. On scanner success it drains capture and keeps the final observation per item.
   Cancelled, failed and empty scans skip sync. The standalone passive sniffer
   keeps its original periodic upload behavior.
3. The session saves the batch under `$XDG_DATA_HOME/hdv/scans` (normally
   `~/.local/share/hdv/scans`) and uploads it to your Supabase project.
4. It reads Astrub history for queued phone checks, then scanned items,
   deduplicated and spaced by one second. Three errors stop the pass.
   A failed read does not generate a difference. The adjacent
   `*.changes.json` lists positive totals absent from or different on Astrub.
   These files stay local. Review them before sharing and clear old scans
   when no longer needed. No submissions go to Astrub.

## Phone

Enter your profession levels under **Player settings**. For a 500,000 K wallet,
50,000 K reserve and a 500k cap, each option can spend up to 450,000 K including
listing fees. Settings are local to the device and shared across sign-ins.
Character level is informational. Craft eligibility uses each profession level.

- **Crafts** loads DofusDB recipes for your professions, then compares scanned
  prices. The shopping list mixes whole packs and singles, charges for leftovers
  and assumes repeated packs are available at the same price. It uses the ×1
  listing for one finished item.
- **Split lots** compares each larger pack to every smaller size. Buying
  one ×100 and listing ten ×10 incurs ten fees. Results are alternatives,
  ranked by net profit then ROI. They do not predict demand or sale time.
- **Verify** prioritizes missing prices by the number of affected recipes.
  Check Astrub queues a read for the next completed scan. Pull down to refresh.

For each listing, the fee is 2% rounded down to whole kamas. A 9,489 K sale
with 7,335 K in purchases costs 189 K to list and nets 1,965 K (26.8% ROI on
purchases) if it sells. Check in-game stock, stats and prices before spending.

By default, local and Astrub totals must match for the same item and lot and
both must be under six hours old. Astrub dates are interpreted as Europe/Paris.
A missing or ambiguous time cannot verify a price. The optional local mode
uses recent scans even when Astrub is stale, missing or different. Such options
are marked unverified. A newer manual entry blocks that lot until rescanned.

## Optional Linux checks

```sh
hdv-sniffer --verify 13919
hdv-sniffer --manual 13919 1 1487
```

Verify reads the current Astrub lots and refreshes the database cache.
Manual takes an item ID, lot size and full lot price. Replace the sample
values with a real observation. This records an unverified price in Supabase.
