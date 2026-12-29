# hdv

Personal Dofus HDV price tracker.

[Draconiros setup, scanning and mobile price checks](docs/behavior.md)

## Development environment

Every tool comes from the Nix flake. Enter the dev shell with:

```sh
nix develop
```

`.envrc` is `use flake`, so with direnv, `direnv allow` once and the shell
loads on `cd`.

## Tasks

`just` is the entry point:

```sh
just          # list every recipe
just ci       # every check CI runs; run it before pushing
```

## Apps

- `apps/web/`: its recipes run as `web::<recipe>`.
- `apps/sniffer/`: its recipes run as `sniffer::<recipe>`. It reads the game's
  traffic; see [its README](apps/sniffer/README.md) to run it.

`just --list <app>` shows what an app can do.

## Releasing

A release takes two commands, with a PR between them, from an up-to-date
`main` (both need `gh auth login`):

```sh
just release 1.2.0          # opens the release PR: version bump + CHANGELOG.md
just release-publish 1.2.0  # once it is merged: tags main, creates the GitHub release
```

The tag starts `cd.yml`, which attaches the binaries to the release.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

## Live phone preview

Run `just live` from the default Nix dev shell. Scan the terminal QR code
with your phone on the same trusted Wi-Fi. Save a React or CSS edit to see
it update in the browser. Stop the server with Ctrl+C.

If the wrong adapter is selected, pass the computer's Wi-Fi IPv4 address,
for example `just live 192.168.1.42`. Vite starts at TCP port 5173 and prints
the actual URL if the port is busy. The phone must be able to reach that port.

This serves the development UI over HTTP with the regular backend. Use only
on a trusted private network. The browser has separate login and profile
storage from the APK. Native Android behavior still needs an APK.

## Test on Android

From the repository root in the default dev shell, run `just apk`. It enters
the Android shell automatically and writes a signed ARM64 APK and SHA-256
checksum under `dist/android/`. Copy the APK to your phone and open it to install.

Use the same signing key as your installed app. The default path is
`~/.config/android-keys/hdv.jks` (override with `ANDROID_KEYSTORE`). If you
have never created a key, run
`nix develop .#android --command just web::android-keystore` once.
The build prompts for its password unless `ANDROID_KEYSTORE_PASSWORD` is set.
This build uses the regular app ID, version and backend. Installing it can
update your existing HDV app.

To share a test build, push your commit, sign in with `gh auth login` and run
`just apk-publish` from a clean checkout. It rebuilds and uploads the APK and
checksum to a GitHub prerelease visible to repository readers. Each commit gets
one `android-test-<short SHA>` tag. The normal release workflow stays separate.
