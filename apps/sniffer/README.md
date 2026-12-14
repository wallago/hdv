# sniffer

The `hdv-sniffer` command watches the Dofus 3 game's network traffic while you play and prints the
messages it can decode, including auction house (HDV) prices. With a
`[supabase]` table in its config, it also stores those prices in Supabase,
where the web app ranks the deals.

## Is it safe for my account?

It's passive. The kernel hands libpcap a *copy* of each packet; the sniffer
reads that copy and never sends, blocks or changes anything, so the game and
its servers see exactly the traffic they would without it. It doesn't touch
the game's memory or files either.

That said, Ankama's terms frown on third-party tools in general. Use it on
your own account, knowing that.

## How it works

```text
game  ──TCP──>  Ankama server        (normal traffic, untouched)
        │
        └─ copy ─> libpcap ─> sniffer
                               1. headers: keep only the TCP data      (capture/packet.rs)
                               2. stream:  glue packets back together,
                                           cut length-prefixed frames  (capture/stream.rs)
                               3. proto:   decode each frame as
                                           protobuf, without a schema  (capture/proto.rs)
```

What we expect, and what this run will confirm or not:

- **The game server is on TCP port 5555**, without TLS, so the bytes are
  readable as they are.
- **Each message is a protobuf message, prefixed by its length** as a
  varint. TCP cuts the stream into packets however it likes, so one packet
  can hold half a message or several; step 2 handles that.
- **Each message carries its type name**, as text starting with
  `type.ankama.com/` (protobuf's `Any`). Ankama obfuscates those names (they
  look like `bqf` or `ixc`), and they can change with each game update. So we
  can't look up "the HDV price message" by name: we have to find it.

Protobuf can be read without its schema, because every field on the wire
says its number and how its value is encoded. We don't know what field
`2.3.1` *means*, but we can print it. That's how we'll find prices: you look
at a price in game, and ask the sniffer which message holds that number.

## Running it on NixOS

Capturing packets needs root (or the `CAP_NET_RAW` capability), so the
binary runs under `sudo`. From the repo root:

```sh
nix develop                   # brings cargo and libpcap
just sniffer::sniff           # builds, then runs `sudo hdv-sniffer -v`
```

Then launch Dofus, log in, open the HDV and browse. With `-v` only prices
and uploads show; add a `v` (`-vv`) to see every message go by:

```text
DEBUG New message type: bqf
DEBUG server → client    812 B  bqf > ixc
```

Stop with Ctrl-C; it prints a summary of every message type it saw, most
frequent first.

### Finding the price message

1. In the HDV, open an item and note a price you see, say **12 345** kamas.
2. Run the sniffer looking for that number:

   ```sh
   just sniffer::sniff --find 12345
   ```

3. Close and reopen that item in the HDV. Each message holding `12345`
   is printed as a tree, with the path of the field that matched:

   ```text
   WARN Found 12345 in bqf > ixc (server → client) at field 2.1.3.2
   ```

   Use `--find` more than once to look for an item's three prices (×1, ×10,
   ×100) together: the message that holds all of them is the one we want.

`-vvv` prints the tree of *every* message, which is a lot, but is the way to
explore what else a message holds (item ids, quantities…).

### Prices

The prices are in the message the server sends when you open an item in the
HDV (`kjo` at the time of writing, `jzs` before). Each one is printed as:

```text
INFO HDV item 16487 (type 38):  x1 999  x10 11 662  x100 167 659  x1000 1 999 999
```

Opening an item also sends its **daily average price over the last 30
days** (`ivo` at the time of writing). Each day is stored as that item's
average, which is what the deals compare lots against:

```text
INFO HDV item 16211 history: 31 days, average 9898 on the last one
```

Opening the HDV used to send the **average price of every item** at once
(`isr`). Save that table to a CSV file with:

```sh
just sniffer::sniff --averages ~/averages.csv
```

Ankama renames messages with game updates. The sniffer also reads any
message shaped like the price list or the average table, whatever its name,
and logs the new name to set as `prices_message` or `averages_message` in the
config (see `config.example.toml`). If those lines still stop showing, the
shape changed too: find the new message with `--find` and a price you see.

### Storing prices in Supabase

Add the project to your config (see `config.example.toml`):

```toml
[supabase]
url = "https://kphqqjsdrjmjnpkhjoih.supabase.co"
key_file = "/run/secrets/hdv-supabase-key"
```

The key is the project's **secret** key (Supabase dashboard, Project
settings, API keys). It can write anything, so it stays on your PC: in a
sops-nix or agenix secret named by `key_file`, or in `$SUPABASE_SECRET_KEY`
(`just sniffer::sniff` keeps that variable through `sudo`). Never commit it.

Every 10 seconds the sniffer sends what it read: the lot prices of each item
you open, and the average price table when it changes. If Supabase can't be
reached (no network, or the free project is paused after a week idle), the
batch waits in `~/.local/share/hdv/pending.jsonl` (root's, under `sudo`)
and goes out first on the next upload, even in a later run. Replaying a
capture uploads too, with the time it was recorded.

### Recording a session to replay

Record once, replay as often as you like without the game running:

```sh
sudo nix run nixpkgs#tcpdump -- -i any -w hdv.pcap tcp port 5555
just sniffer::replay hdv.pcap -vvv
```

A capture holds your whole session, login included: keep it to yourself.

### If nothing shows up

- **No packets at all** (the summary says `0 data packets`): the game may
  use another port. While it runs, `sudo ss -tnp | grep -i dofus` lists its
  connections; the remote port is the one to pass as `--port`.
- **Packets, but `0 decoded as protobuf`**: the framing guess above is wrong,
  or the traffic is encrypted. Run with `-vv`: each frame that failed shows
  its first bytes in hex, which tells us what to try next.

## Settings

`hdv-sniffer --help` lists the flags. Use `nix run .#hdv-sniffer -- --help`
to inspect them through the flake. The interface and port can also go in a
config file, see `config.example.toml`; under `sudo` it's read from root's
`~/.config/hdv/config.toml`, so passing `--config` is simpler.
