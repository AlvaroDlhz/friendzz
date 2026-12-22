# How friendzz works

The technical side of friendzz: how nodes talk, what is encrypted and how, and
every limitation we know of. For what the app does, see the
[README](../README.md); to set it up, see [CONTRIBUTING.md](../CONTRIBUTING.md).

## The pieces

- `crates/core`: the node. Identity, signed events, storage, sync, network and
  voice. It knows nothing about the interface.
- `crates/web`: the node compiled to WebAssembly. It runs in a Web Worker,
  because the browser only gives the database the file access it needs there.
- `app/src`: the interface (Svelte 5 and TypeScript). `app/src/lib/web` joins
  it to the node.

Nodes connect over [iroh](https://iroh.computer) (QUIC). Data is stored with
SQLite, encrypted by SQLCipher, in the site's private storage (OPFS).

## Protocol

- **Identity:** an Ed25519 key created on first start. There are no accounts.
- **Logs:** each direct conversation and each server is a log of signed
  events. Every author numbers their own without gaps, so two nodes catch up by
  comparing the last number they hold from each author.
- **Delivery:** new events are forwarded live to connected members. Whatever
  someone misses, they get when they reconnect with any member who has it.
- **Servers:** the identifier derives from its creator's key. That person owns
  it and names administrators, who also manage channels. Any member can invite,
  unless invites are closed, and can revoke their own invites.
- **Moderation:** the owner and administrators can silence a member and remove
  other people's messages (only the owner can remove the owner's). Expelling
  and banning is up to the owner: an expelled person can come back with another
  invite, a banned one can't.

### Old and new versions together

There is no server, so different versions talk to each other: someone who
hasn't reloaded the page yet, for example. To keep the old one working:

- New event (`Payload`) and network message (`Msg`) types are always added at
  the end. Existing ones never change.
- What a version doesn't understand, it stores unread, tells the person to
  update, and applies once the new version starts.
- Adding either one bumps `PROTO_VERSION`.

## Security

friendzz only uses existing libraries (RustCrypto, SQLCipher, iroh). **The
design that combines them has not been audited by a third party.**

- **Connections:** on top of iroh's TLS 1.3, each connection agrees on a hybrid
  X25519 + ML-KEM-768 key and encrypts everything with XChaCha20-Poly1305. The
  aim is that traffic recorded today can't be decrypted later with a quantum
  computer.
- **Signatures:** events and profiles are signed with Ed25519 and ML-DSA-65.
  Each contact's post-quantum key is pinned the first time it is seen, and
  contact and invite codes carry its fingerprint.
- **Messages:** their content (messages, edits, reactions) is stored and
  forwarded encrypted with a key of its author, which rotates every 7 days or
  1000 uses. Keys only travel between members, over the encrypted channel.
- **Files:** each one is encrypted with its own key, which travels inside the
  message. Any member can serve it, but only someone who can read the message
  can open it. When the message is deleted, cooperating nodes delete the file.
- **Voice and video:** they go from each participant to the others in the
  channel, up to 8, in QUIC datagrams encrypted again with a key of that
  connection. Nothing is stored.
- **On disk:** the database key is in the same browser. It protects against
  someone copying the database files alone, not against someone using that
  browser.
- **Your IP:** a web page can't open direct connections, so everything goes
  through a relay: today, iroh's public ones, run by n0. Contacts don't see
  your IP. The relay does, and who connects to whom, but not the content.

## Known limitations

- Names of servers and channels and the member list are not encrypted per
  message (they are by the channel). Neither is who is in a voice channel and
  when.
- Old message keys are kept so that newcomers can read the history: if an
  unlocked computer is stolen, everything can be read.
- Encrypting an old database may leave remains of clear data in free disk
  blocks.
- Anyone who knows your contact code can write to you. There is no blocking.
- Whoever leaves a server, or is expelled or banned, stops receiving new
  things but keeps everything they had already received.
- Data lives in each person's browser with no backup: clearing the site's data
  loses the profile and the messages.
- Every member connects to all the others, which doesn't scale to large
  servers.
- You can only edit your own messages.
- Deleting a message hides it, but the original event stays in each node's log.
- Files are up to 100 MB, and videos only play once fully downloaded.
- Voice and video go through the relay, so they arrive with some extra delay.
  Video is modest: camera at 360p and screen at 720p.
- What an older version dropped because it depended on something it didn't
  understand can't always be recovered after updating.

## Running the interface with a node outside the browser

The `devserver` example exposes a node over HTTP on `127.0.0.1`. It is only for
development and has no authentication:

```bash
cargo run -p friendzz-core --example devserver -- /tmp/node-a 7701 local mudo
cargo run -p friendzz-core --example devserver -- /tmp/node-b 7702 local mudo
pnpm --dir app dev
```

Then open `http://localhost:5173/?api=7701` and
`http://localhost:5173/?api=7702`. With `mudo` ("mute") the node doesn't use
the computer's microphone and speakers; voice channels still work, in silence.

## Publishing (maintainers)

```bash
app/scripts/deploy-web.sh              # a preview on Vercel
app/scripts/deploy-web.sh --prod       # the main address
app/scripts/deploy-web.sh --comprobar  # download and check, upload nothing
```

Run it from the latest commit on `main`, once its checks are green. Nothing is
compiled on your computer: the script downloads the site GitHub built for that
exact commit, checks where it came from and uploads it. It needs `gh` signed in;
the Vercel key stays on your computer. If GitHub is down, add `--aqui` ("here")
to build and upload what is in your folder instead.

There is nothing to install or update: everyone gets the new version when they
reload. Before publishing, check that
[existing profiles still open](../CONTRIBUTING.md#profiles-from-the-published-version).
The script stops if it finds a private path of your computer in what it is
about to upload.

## The old desktop app

friendzz had an app for Windows and Linux that is no longer maintained. Its
last code is at the
[`ultimo-escritorio`](https://github.com/AlvaroDlhz/friendzz/tree/ultimo-escritorio)
tag (commit `b049cb9`). Installed copies get no more updates, security fixes
included, and their profiles and messages can't be moved to the browser.
