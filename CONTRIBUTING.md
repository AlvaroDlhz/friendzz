# Contributing to friendzz

Thanks for wanting to help. friendzz is a chat app with no central server:
every open tab is a node that keeps its own encrypted data and syncs with the
others. That design shapes most of the rules below, so please read this page
before your first pull request.

You can write issues and pull requests in **English or Spanish**. The code,
its comments and the commit messages are in Spanish; you don't need to be
fluent, but keep new comments in Spanish when you can (a translator is fine).

## Ways to help

- **Report a bug** or **suggest an idea**: open an issue with one of the
  templates. Search first; a 👍 on an existing issue helps us prioritise.
- **Pick up an issue**: look for
  [`good first issue`](../../labels/good%20first%20issue) or
  [`help wanted`](../../labels/help%20wanted). Leave a comment saying you're
  on it, so two people don't do the same work. If you go quiet for two weeks,
  someone else may take it over.
- **Translate**: the interface is in Spanish, English, German, French,
  Italian and Portuguese (`app/src/lib/locales/`).
- **Test on your computer**: Chrome and Edge on Windows, Linux or macOS, and
  also Firefox and Safari, which nobody has tested yet. Reports of what works
  are useful too.

**friendzz is a web app for computers only.** It is designed for Chrome and
Edge on a computer and will never be adapted to phones or tablets, so we don't
accept mobile proposals or pull requests.

There used to be an installable app for Windows and Linux. It is no longer
maintained; its last code is at the
[`ultimo-escritorio`](../../tree/ultimo-escritorio) tag (commit `b049cb9`).

For anything large (a new feature, a change to the network protocol, a new
dependency), **open an issue first** and wait for a yes before writing the
code. It saves you from a pull request that can't be merged.

## Security problems

Never report a vulnerability in a public issue. See [SECURITY.md](SECURITY.md).

## Project layout

| Path | What it is |
| --- | --- |
| `crates/core` | The node: identity, signed events, storage, sync, network, voice. No UI. |
| `crates/web` | The node compiled to WebAssembly, which is what runs in the browser. |
| `app/src` | The interface (Svelte 5 + TypeScript). |
| `app/src/lib/web` | What joins the interface and the node: worker, service worker, audio, capture. |

[How friendzz works](docs/how-it-works.md) explains the protocol, the encryption
and the sync.

## Setting up

You need [Rust](https://rustup.rs) (stable), [Node](https://nodejs.org) 24 and
[pnpm](https://pnpm.io/installation) 11. These steps are written for Linux
(Ubuntu or Debian), where they are tested. On Windows, use WSL. On macOS,
install `llvm` and `lld` with Homebrew, because Apple's `clang` can't compile to
WebAssembly; tell us how it goes, as we haven't tried it.

```bash
# Once: what it takes to compile the node to WebAssembly
sudo apt install -y clang lld llvm
rustup target add wasm32-unknown-unknown
# Has to be the same version as `wasm-bindgen` in crates/web/Cargo.toml
cargo install wasm-bindgen-cli --version 0.2.130 --locked

# From the root of the repository
pnpm --dir app install
app/scripts/build-wasm.sh --dev  # the node, to WebAssembly
pnpm --dir app dev               # then open http://localhost:5173
```

The first build compiles every dependency: it can take 10 minutes or more, and
about 7 GB of disk if you also run the tests. After that, changes in `app/src`
show up at once. If you touch `crates/`, run `build-wasm.sh --dev` again and
reload.

Each address keeps its own profile, so `http://127.0.0.1:5173` is a second
person on the same computer. Only one tab per address can be open.

The node's tests run outside the browser: several real nodes, no internet. On
Linux they need the sound libraries:

```bash
sudo apt install -y libasound2-dev libpulse-dev
cargo test -p friendzz-core
```

You can also connect the interface to a node running outside the browser with
the `devserver` example (see
[How friendzz works](docs/how-it-works.md#running-the-interface-with-a-node-outside-the-browser)).

## Before you open a pull request

Run what CI runs:

```bash
cargo test -p friendzz-core
cargo clippy -p friendzz-core
pnpm --dir app check             # types (needs the wasm build above)
pnpm --dir app i18n              # every phrase translated in every language
pnpm --dir app convertir         # Word to PDF, in a real Chrome
pnpm --dir app build             # the web compiles
```

`clippy` still shows some old warnings: just don't add new ones.

With [cargo-nextest](https://nexte.st) installed, `cargo nextest run -p friendzz-core`
runs the same tests faster, as CI does. The slow tests marked `#[ignore]` run in CI
on every push to `main`, so you don't need to run them on your computer.

If you can push to this repository, one command runs everything on several GitHub
machines at once, uncommitted work included, without touching your branch or files:

```bash
app/scripts/prueba-en-github.sh                  # everything
app/scripts/prueba-en-github.sh interfaz perfil  # only these groups
app/scripts/prueba-en-github.sh --revisar        # only show what it would upload
```

The groups are `nodo` (the node's tests, slow ones included), `interfaz` (types,
translations, Word to PDF) and one per file in `app/scripts/recorridos/`: walks
through the real web app in a headless Chrome, with made-up people. They check the
touch screen, that the desktop looks the same as in `main`, and that a profile
created by `main` still opens. If you change the desktop on purpose, `escritorio`
fails and its `*-diferencia.png` screenshots show what changed. To add a walk, add a
file to that folder.

It can also build for you, without running tests: `--compilar` leaves the node's wasm
in `app/src/lib/web/pkg`, ready for `pnpm dev`. Add `--dist` for the built web app too,
or `--optimizada` for a release build. It takes about two minutes, or one if the Rust
code hasn't changed since a recent run. If you already have a warm local build, a small
Rust change may be quicker at home. It's for trying and measuring changes: what gets
published is always built from `main`.

**What you test becomes public**: a temporary `prueba/…` branch until it ends, and
the logs and screenshots for three days. The command only uploads files from an
allowed list and stops if something looks like a key or private data, but don't use
it for security fixes that aren't published yet.

And check these by hand:

- **Every new interface text is translated.** Add it in Spanish in the
  component and its translations in `app/src/lib/locales/*.ts`;
  `pnpm i18n` tells you what's missing. A rough translation is fine; native
  speakers will polish it.
- **Old versions keep working.** There is no server, so different versions
  talk to each other. New event types (`Payload`) and network messages
  (`Msg`) are only ever **added at the end**; existing ones never change.
  When you add one, bump `PROTO_VERSION`. The details are in
  [How friendzz works](docs/how-it-works.md#old-and-new-versions-together).
- **No new cryptography.** Only use existing, reviewed libraries
  (RustCrypto, SQLCipher, iroh). Changes to how they are combined need an
  issue and a careful review first.
- **Nothing leaks.** Message content stays encrypted on disk and on the
  network; no telemetry, no calls to outside services.
- **It works in the browser.** Code in `crates/core` has to compile for
  `wasm32-unknown-unknown`.

### Profiles from the published version

Profiles live only in each person's browser, so a new version must open the
ones that already exist. Run this before publishing, and whenever you change
how something is stored (`crates/core/src/store.rs`):

```bash
git worktree add --detach /tmp/friendzz-published <published commit>
(cd /tmp/friendzz-published && app/scripts/build-wasm.sh &&
  pnpm --dir app install --frozen-lockfile && pnpm --dir app build)
app/scripts/build-wasm.sh && pnpm --dir app build
node app/scripts/perfiles.mjs /tmp/friendzz-published/app/dist app/dist
```

You have the right commit if the `index-*.js` name in its `dist/index.html`
is the one the public site loads. The script creates three made-up people with
the published version, fills their profiles, opens them with yours and lists
anything missing. It takes a few minutes, uses a throwaway Chrome profile and
needs internet (they connect through the public relay, like the site does).

## Pull requests

- One topic per pull request. Small ones get reviewed faster.
- Link the issue (`Closes #123`).
- Describe what you changed and **how you tested it** (which browser and
  system, how many nodes).
- Screenshots or a short video for any visible change.
- Keep your branch up to date with `main`; we squash when merging.
- A maintainer has to approve before merging, and CI must pass.
- [CodeRabbit](https://coderabbit.ai), an automated reviewer, may comment on
  your pull request. If it doesn't start by itself, ask for it with a comment:
  `@coderabbitai review`. It is only an aid and it can be wrong: you don't have
  to follow it, its review is not required to merge, and **a person always
  decides**.

## Licence

friendzz is dual-licensed under [MIT](LICENSE-MIT) or
[Apache 2.0](LICENSE-APACHE), at your option. By contributing you agree that
your contribution is licensed the same way, with no additional terms.

## Code of conduct

Everyone taking part agrees to the [code of conduct](CODE_OF_CONDUCT.md).
