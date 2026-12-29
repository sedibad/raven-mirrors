# raven-mirrors

Fast, verified mirror ranking for Arch Linux, BlackArch and other Arch based
distributions, written in safe Rust. It tests mirrors for speed, checks that
their package database is complete and fresh (and signed, where a repository signs it), and writes the
best ones to a mirrorlist.

> **Status: 0.3, beta.** Arch and BlackArch were tested on real systems.
> The other targets only have unit tests. See [Limitations](#limitations).

## Install

```sh
cargo build --release
sudo install -Dm755 target/release/raven-mirrors /usr/local/bin/raven-mirrors
```

Needs Rust 1.100 or newer. `gnupg` (for `gpgv`) is needed for signature checks.

## Use

```sh
# print the ranking
raven-mirrors arch

# save it (the old file is kept as .raven-bak)
sudo raven-mirrors --allow-root --save /etc/pacman.d/mirrorlist arch
sudo raven-mirrors --allow-root --save /etc/pacman.d/blackarch-mirrorlist blackarch

# undo the last save
sudo raven-mirrors --allow-root rollback /etc/pacman.d/mirrorlist
```

Other commands: `doctor`, `probe URL`, `history`, `compare OLD NEW`,
`lint FILE`, `import FILE`, `timer`, `hook`, `merge-pacnew`, `config-example`,
`completions`, `man`. Run `raven-mirrors --help` for everything.

Keep it fresh automatically:

```sh
sudo raven-mirrors timer arch --output /etc/pacman.d/mirrorlist
sudo systemctl daemon-reload && sudo systemctl enable --now raven-mirrors.timer
```

## Profiles

The defaults suit an ordinary connection. On a VPN or a weak line the same
settings make many healthy mirrors look dead (too many parallel tests, too
little time to download enough bytes), so pick a profile:

```sh
raven-mirrors --profile vpn arch     # fewer parallel tests, more time per mirror
raven-mirrors --profile weak arch    # even gentler, for a bad or unstable line
raven-mirrors --profile fast arch    # good line: strict, drops slow mirrors early
```

`normal` is the default. A profile only fills in settings you did not choose:
the command line wins, then environment variables, then the config file, then
the profile (`RAVEN_MIRRORS_PROFILE` sets it for a service or timer). A profile also gives the database download for verification more time
(90 s for `vpn`, 240 s for `weak`, 30 s otherwise) and raises, never lowers, the time and
attempts for fetching the mirror list. If more
than 30% of the tests fail or are too slow, the run says so and suggests a
gentler profile. A VPN also measures the path through the VPN, not your own line,
so rank without it when you can and keep the VPN for downloading.

## How it ranks

1. Load the mirror list, filter by protocol and country, drop duplicates.
2. Speed test one mirror per country, then the best and neighbouring countries.
3. Retry mirrors that only failed to connect (a busy link can cause that).
4. Retest the top mirrors in several rounds and take the median.
5. At most `--max-per-operator` mirrors per operator are kept (default 3).
6. Verify the best mirrors (see below).
7. Score them (speed, latency, stability, freshness, past reliability), save, report.

`--rank-by speed` ranks by download speed only.

## Security

* `#![forbid(unsafe_code)]`, no known vulnerable dependencies (`cargo audit`, `cargo deny`).
* https only by default. A mirror may only redirect inside its own organisation and never from https to http.
* The database of each mirror is compared with the official server over https:
  newest build date (`--max-db-lag`), package count, and package versions
  (`--max-package-lag`).
* **Signatures:** `--signatures warn|require` checks the detached `.sig` of each database
  with `gpgv` and the pacman keyring. A bad signature always drops the mirror, `require`
  drops mirrors without a valid one. It is **off by default**: the Arch and BlackArch
  databases we tried have no `.sig` (HTTP 404), so there is nothing to check there. It is
  for repositories that do sign their database. Packages are still verified by pacman.
* Mirrors whose name resolves to a private, loopback or link-local address are dropped
  (`--allow-private-addresses` to keep them). The `stdin` target is exempt.
* Remote text is sanitised before it reaches the output, saves are atomic with a backup.

## Limitations

* Only Arch and BlackArch were run on real mirrors. artix, manjaro, cachyos,
  endeavouros, archarm, openbsd and the others are covered by unit tests only.
* Signature checking is only tested with a local key against a fake mirror, never against a
  real signed repository. It trusts every key in the keyring you give it, like pacman after
  `pacman-key --populate`.
* A mirror that redirects to a different company (for example to a CDN) is rejected.
* The speed test file can be tiny or fake on some targets, so speed numbers there
  are less reliable. `--no-verify` and the `stdin` target skip the database checks.
* `lastsync` based freshness (as used by the Arch mirror status page) is not implemented.
* Country neighbours come from straight-line distance between one point per country,
  not from real network links, so they are a good guess, not a measurement.

## Configuration

`raven-mirrors config-example > ~/.config/raven-mirrors/config.toml`. Command line
options and `RAVEN_MIRRORS_*` variables always win over the file.

## License

MIT, see [LICENSE](LICENSE). The country table (`data/countries.tsv`) is our own:
ISO codes, English names, and one coordinate per country. Neighbour distances are
computed from it at build time.
