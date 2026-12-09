# neoc-vnd-bollard

[![Live CI status](https://github.com/flying-dice/neoc-vnd-bollard/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/flying-dice/neoc-vnd-bollard/actions/workflows/ci.yml)

<a href="https://github.com/flying-dice/neoc-vnd-bollard/actions/workflows/ci.yml">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/flying-dice/neoc-vnd-bollard/metrics/dashboard.dark.svg">
    <img alt="CI metrics dashboard for neoc-vnd-bollard: feature coverage, unit coverage and benchmark timings from the hosted CI artifacts. Click for the CI runs." src="https://raw.githubusercontent.com/flying-dice/neoc-vnd-bollard/metrics/dashboard.light.svg" width="420">
  </picture>
</a>

The CI badge is live. The dashboard is read from a dedicated `metrics` branch and is meant to show the figures of this
repository's own hosted CI artifacts (feature coverage, unit coverage, benchmark timings), rendered by the pinned metrics
reporter. Automatic publishing to that branch is pending [NeoC PR #127](https://github.com/flying-dice/neoc/pull/127):
until it lands, the branch is filled by hand from CI artifacts. When this README was written the repository had no
`metrics` branch yet, so the image does not render until one is published. This README states no coverage percentage and
no benchmark result: read them from the dashboard and from the CI runs, which are the evidence.

`bollard` is the Docker Engine API as a native [NeoC](https://github.com/flying-dice/neoc) module: a Rust crate over the
[bollard](https://crates.io/crates/bollard) crate with a Luau API, built as a shared library (`neoc-bollard.so`, `.dylib` on
macOS) that `neoc` loads with `require("@bollard")`. It is the former `vnd:bollard` client, ported from `_legacy/` with
the same calls, options, Docker-shaped tables, streams and typed errors. Its declarations are
[`types/bollard.d.luau`](types/bollard.d.luau).

## Get the library

Built against **NeoC v0.3.0**. A module is required through a `.luaurc` alias and granted by its library's name
(`--allow bollard`, never the alias). Each `v<version>` tag publishes one archive per machine through `release.yml`, with
a `.sha256` next to it. `Cargo.toml` says `0.1.0`; **no `v0.1.0` tag or GitHub release existed when this was written**, so
the download below does not work until it is tagged.

| machine | `t` | `e` |
|---|---|---|
| Linux x86-64 | `x86_64-unknown-linux-gnu` | `so` |
| Linux arm64 | `aarch64-unknown-linux-gnu` | `so` |
| macOS arm64 | `aarch64-apple-darwin` | `dylib` |
| macOS x86-64 | `x86_64-apple-darwin` | `dylib` |

```sh
v=0.1.0 t=x86_64-unknown-linux-gnu e=so   # your machine's row
a=neoc-bollard-$v-$t.tar.gz
u=https://github.com/flying-dice/neoc-vnd-bollard/releases/download/v$v
curl -fsSLO "$u/$a" && curl -fsSLO "$u/$a.sha256" && shasum -a 256 -c "$a.sha256" &&
  mkdir -p native && tar xzf "$a" -C native "neoc-bollard.$e" "types/bollard.d.luau" &&
  mv "native/neoc-bollard.$e" "native/bollard.$e" && rm "$a" "$a.sha256"
```

Nothing is unpacked unless both downloads succeed and `shasum` prints `OK`. Then, in your project:

- `.luaurc`: `{ "aliases": { "bollard": "./native/bollard" } }`
- grant: `neoc.json` `{ "allow": ["bollard"] }`, or `neoc run --allow bollard main.luau`
- `local bollard = require("@bollard")`

The bare-name lookup (`require("bollard")` with `LUA_CPATH`) still works in v0.3.0 but is deprecated and retired after it.
Don't commit `native/`. Native modules aren't supported on Windows. See
[NeoC's native-modules guide for v0.3.0](https://github.com/flying-dice/neoc/blob/v0.3.0/_docs/native-modules/neoc.md).

**What the grant means.** Whoever can use a Docker socket can run a container that mounts the host's root: it is root on
the host. A native library also has the process's full power. A script holding `bollard` is therefore trusted with the
machine; give the grant only to apps that need it, and trust where the file came from (the `.sha256` checks the archive
against its download, not its publisher).

The archive's declarations declare `require("bollard")` only, so luau-lsp rejects `require("@bollard")` with them as they
are. Leave the file alone and give luau-lsp a copy that also accepts the alias:

```sh
awk '{ print } $0 == "declare require: ((path: \"bollard\") -> bollard)" { printf "\t& ((path: \"@bollard\") -> bollard)\n" }' \
  native/types/bollard.d.luau > bollard.alias.d.luau
```

## Example

From the doc comments of `connect` and `list_containers`, which run as unit tests against a loopback port nothing
listens on, so no daemon is reached and the call is refused as `connect`:

```luau
local bollard = require("@bollard")

-- the usual call is `bollard.connect()`, or `{ host = "tcp://10.0.0.5:2375", timeout = 10 }` for a remote daemon
local none, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
assert(none == nil and err ~= nil and err.kind == "connect")

local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 2 }))
-- with a daemon: for _, container in assert(docker:list_containers(...)) do print(container.Id, container.State) end
local blog, refused = docker:list_containers({
	all = true,
	filters = { label = { "com.docker.compose.project=blog" } },
})
assert(blog == nil and refused.kind == "connect")
```

Every function in the declarations carries such an example. `src/lib.rs` also shows the full life of a container
(`create_container`, `start_container`, `logs` with `follow`): it changes whatever daemon `connect()` finds, so run it
only against a daemon you can throw away.

## API

A call returns `(value, nil)` or `(nil, err)`. Docker's bodies and answers use Docker's field names (`Id`, `Names`,
`HostConfig.PortBindings`), typed field by field; a field Docker does not have is refused. This module's own options
are lower-case (`all`, `force`, `filters`), and an option a call does not have is raised as a wrong argument with its
place. A filter's values are always a list (`status = { "running" }`). A JSON `null` is `nil`.

| area | calls |
|---|---|
| connect | `bollard.connect(opts?)` (`host`, `timeout` seconds, default 120, `tls = { ca, cert, key }`); sends nothing until the first call |
| daemon | `ping`, `version`, `info` |
| containers | `list_containers`, `inspect_container` (`(nil, nil)` when absent), `create_container(body, { name, platform })`, `start_container`, `stop_container`, `restart_container`, `rename_container`, `kill_container`, `pause_container`, `unpause_container`, `remove_container`, `stats`, `exec` (exit code and output, at most 64 MiB, else `too_large`) |
| streams | `logs`, `events`, `pull_image`, `build_image(context, opts?)` (classic builder; tar as string or buffer): each returns a stream with `next()` (`(item, nil)`, `(nil, err)`, `(nil, nil)` at the end), `items()` and `close()` |
| attach | `attach_container` returns an `Attach`: `next()`, `items()`, `write(data)`, `close_input()` |
| files | `upload_to_container(name, { path, no_overwrite_dir_non_dir }, archive)` |
| images | `list_images`, `pull_image`, `build_image`, `remove_image`, `prune_images` |
| volumes | `list_volumes`, `create_volume`, `remove_volume`, `prune_volumes` |
| networks | `list_networks`, `create_network`, `remove_network` |

Without `host`, `DOCKER_HOST` is used, then `/var/run/docker.sock`, Docker Desktop's `~/.docker/run/docker.sock` and a
rootless daemon's `$XDG_RUNTIME_DIR/docker.sock`. A client's first call asks the daemon for its API version so that an
older daemon is spoken to in a version it has. Container, image, volume and network names, and signals, are validated
before anything is sent.

### Errors

`err` is a table with a stable `kind`, a `message` and `op` (`bollard.Client:ping`); the text Docker gave is `reason`.

| `kind` | when |
|---|---|
| `invalid_input` | cannot be sent, or Docker answered 400: an option out of range, a host that is not a URL, an unreadable certificate, an empty `exec` command |
| `connect` | no daemon could be reached: no socket, nothing listening, host refused |
| `timed_out` | no answer within the client's `timeout` |
| `not_found` | Docker answered 404 |
| `conflict` | Docker answered 409: a name in use, a running container to remove, a volume in use |
| `api` | any other Docker error, with `status` when there is one; also an error inside a stream (a failed pull or build) |
| `bad_response` | an answer this client could not read |
| `closed` | writing to an `Attach` whose input was closed, or whose connection or script ended |
| `too_large` | a result longer than the module reads into memory (`limit`) |
| `other` | anything else, reported and never hidden |

An argument of the wrong type, a name that is not a name, or an unknown option is raised, not returned.

## Migrating from `vnd:bollard`

The calls, options, tables, streams and error kinds are those of `_legacy/`. What changes:

- **Loading and grant.** `require("vnd:bollard")` becomes `require("@bollard")` through a `.luaurc` alias, and the module
  needs the grant `--allow bollard` (or `"allow": ["bollard"]` in `neoc.json`).
- **Calls block.** A native module cannot yield: every call blocks the script until Docker answers or `timeout` passes,
  and other coroutines do not run meanwhile. `next()` of `events`, or of `logs` with `follow`, can wait for ever: bound it
  with `until` or call `close()` on the stream from elsewhere. Calls run on a runtime of the module's own (two threads,
  started by the first call).
- **Streams have `close()`.** It stops reading; later `next()` calls return `(nil, nil)`.
- **Error text.** It names the call without `vnd:` (`bollard.Client:ping`).
- **Platforms.** Native modules are not supported on Windows in NeoC v0.3.0; releases are built for Linux x86-64 and
  arm64 and macOS arm64 and x86-64.
- **Releases.** `vnd:bollard` shipped inside NeoC. This repository's own releases start at the first `v<version>` tag
  (`Cargo.toml`: `0.1.0`).
- **Live tests.** `_legacy/src/tests.rs` has two `#[ignore]`d tests that need a running Docker daemon (one pulls
  `alpine:3.19`, creates and removes `neoc-vm-bollard-*` containers, volumes and networks, and force-removes leftovers of
  those names). They were not carried over; the root has no test that reaches a real daemon. Do not point such a fixture
  at a shared or production host.

## Tests

The default suite never reaches a Docker daemon, a socket of the machine or the network.

- **Spec.** The five `features/*.feature` files (connecting, arguments, containers, resources, errors), plus the standard
  require, types and performance features from `neoc-module-spec`, run against the built library. Every call goes to a
  fake Docker daemon started per scenario (`tests/support/daemon.rs`: hyper on a loopback port, answering Docker's
  endpoints in its wire shapes and recording the requests), to a loopback port nothing listens on, or to one that
  accepts and never answers.
- **Unit tests** (`src/*_tests.rs`) use the same fake daemon.
- **Bench.** `bench/server.py`, a loopback fake daemon, needs `python3`. It is also the server of the unit benches.

Known: the suite is written against simulated peers, so what it shows is that the module speaks Docker's wire format as
the fake models it. Untested here: a real Docker Engine of any version, TLS to a real daemon, Docker Desktop or rootless
sockets, and a real `build_image`, `attach_container` or long-running `events` against a live daemon. Check CI for what
has run, and for which platforms; nothing here claims all of them.

### Benchmark

`bench/kit.toml` benches `bench/bench.lua` (this module under neoc) against one reference, `lute-net`: the same Docker HTTP
calls spoken by hand on the pinned Lute release through its HTTP client and JSON library (`bench/bench.lute.luau`), both
against the loopback fake daemon. Operations: `ping`, `list_small` (2 containers), `list_large` (500), `inspect`, `logs`
(200 lines), `create` and `upload` (64 KiB). The gate is the kit's, from `kit.toml`: 8 trials; **fail** over 1.5x the
reference's time, **warn** over 1.1x. Per the template, Lute's published linux/arm64 binary is unoptimised, so that
reference is reported NOT MEASURED there. The comparison is against a hand-written client on a fake server, not against
a real daemon, and no result is recorded in this README. The unit benches (`benches/units.rs`, instruction counts) have
a floor, `crate_list_large`, the same list through the bollard crate alone.

## Develop

Every check runs in the neoc module kit, the image of the NeoC version this module builds against, from the repository
root. It builds what it tests and writes reports to `bench/out/`:

```sh
kit() { docker run --rm -v "$PWD:/work" -v neoc-kit-cache:/cache ghcr.io/flying-dice/neoc-module-kit:0.3.0 "$@"; }
kit doctor --strict             # the pins and the DRY rules, as CI checks them; builds nothing
kit spec                        # bench against the lute-net reference, then every feature against the built library
kit spec --coverage --no-bench  # feature coverage, through the features alone
kit coverage-units              # unit coverage, through the unit tests alone
kit lint                        # rustfmt's default style and clippy -D warnings
kit units -- --save-baseline=before                      # instructions per call; then -- --baseline=before
kit profile <bench> --side neoc --save-baseline before   # per-function cost in neoc; then --baseline before
```

`NEOC_REGENERATE=1 cargo test --no-default-features --lib` rewrites the declarations after an API change. CI
(`.github/workflows/ci.yml`, NeoC's `native-module-ci.yml@v0.3.0`) runs the kit's checks on Linux amd64 and arm64 and the
spec on macOS; `release.yml` packages the four targets on a `v<version>` tag.

Two agent skills come with the repository (`git clone --recurse-submodules`, or `git submodule update --init`), linked
for Claude Code from `.claude/skills/`: [neoc-module-dev](.agents/skills/neoc-module-dev/SKILL.md) and
[fd-build](.agents/skills/fd-build/SKILL.md).

## NeoC version

Built against NeoC v0.3.0, pinned together in `Cargo.toml` (`neoc-module`, `neoc-module-spec`, `tag = "v0.3.0"`),
`ci.yml`, `release.yml` and the kit image `:0.3.0`. To move to a newer NeoC, change all of them together and run
`cargo update -p neoc-module -p neoc-module-spec`.

## Licence

MIT or Apache-2.0, at your option: [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
