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
- **Test on your computer**: Chrome and Edge on Windows, Linux or macOS.
  Reports of what works are useful too.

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

The [README](README.md) explains how the protocol, encryption and sync work.

## Setting up

You need Rust (stable), Node 24, pnpm, `clang`, `lld`, `llvm` and
`wasm-bindgen-cli` (same version as the `wasm-bindgen` crate in `Cargo.lock`):

```bash
rustup target add wasm32-unknown-unknown
pnpm --dir app install
app/scripts/build-wasm.sh --dev  # node to WebAssembly
pnpm --dir app dev               # then open http://localhost:5173
```

Each address keeps its own profile, so `http://127.0.0.1:5173` is a second
person on the same computer. Only one tab per address can be open.

The node's tests run outside the browser: several real nodes, no internet. On
Linux they need `libasound2-dev` and `libpulse-dev`.

```bash
cargo test -p friendzz-core
```

You can also connect the interface to a node running outside the browser with
the `devserver` example (see the README) and open
`http://localhost:5173/?api=7701`.

## Before you open a pull request

Run what CI runs:

```bash
cargo test -p friendzz-core
cargo clippy -p friendzz-core
pnpm --dir app check             # types (needs the wasm build above)
pnpm --dir app i18n              # every phrase translated in every language
pnpm --dir app convertir         # Word to PDF, in a real Chrome
```

And check these by hand:

- **Every new interface text is translated.** Add it in Spanish in the
  component and its translations in `app/src/lib/locales/*.ts`;
  `pnpm i18n` tells you what's missing. A rough translation is fine; native
  speakers will polish it.
- **Old versions keep working.** There is no server, so different versions
  talk to each other. New event types (`Payload`) and network messages
  (`Msg`) are only ever **added at the end**; existing ones never change.
  When you add one, bump `PROTO_VERSION`. The README has the details.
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

## Licence

friendzz is dual-licensed under [MIT](LICENSE-MIT) or
[Apache 2.0](LICENSE-APACHE), at your option. By contributing you agree that
your contribution is licensed the same way, with no additional terms.

## Code of conduct

Everyone taking part agrees to the [code of conduct](CODE_OF_CONDUCT.md).
