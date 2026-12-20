# friendzz

**English** · [Español](README.es.md)

friendzz is an open-source, end-to-end encrypted group chat with no central
server: servers, channels, voice and video, right in your browser. Every open
tab is a node that keeps its own encrypted data and syncs with the people you
talk to, through a relay that can't read it.

**Try it: <https://friendzz-gamma.vercel.app>** — nothing to install, no email
and no phone number.

![A channel with messages, a photo, reactions and a poll](docs/images/chat-en.webp)

> [!WARNING]
> friendzz is young, and **nobody outside the project has audited its
> security**. Please don't rely on it where a leak would put someone at risk.
> Read [what it does not protect](#what-it-does-not-protect) first.

## What it does today

- **Direct messages and servers** with channels, replies, threads, editing,
  reactions, mentions, polls, stickers and GIFs.
- **Files** up to 100 MB each, with a viewer for photos and videos.
- **Voice and video channels** for up to 8 people, with camera and screen
  sharing.
- **Shared tools in every channel:**
  - a **board** to draw together,
  - a **wiki** whose articles are validated by the members, and which also
    keeps **skills** (instructions in Markdown for AI assistants),
  - **tasks** and a **calendar**,
  - a **converter** for images, PDF, Word (to PDF or text) and Markdown that works
    inside your browser, without uploading the file anywhere.
- **Moderation:** administrators, silences, expulsions and bans, and invites
  that expire or can be revoked.
- **Six languages:** Spanish, English, French, German, Italian and Portuguese.

| Board | Wiki |
| --- | --- |
| ![A board with a hand-drawn route and a picture](docs/images/board-en.webp) | ![A wiki article validated by two people](docs/images/wiki-en.webp) |

## Where it works

| Browser | Status |
| --- | --- |
| Chrome and Edge on a computer | Supported |
| Firefox and Safari | Not tested yet. [Reports are welcome](CONTRIBUTING.md) |
| Phones and tablets | Not supported, and not planned |

Only one friendzz tab can be open at a time in each browser.

## What it does not protect

- **There is no backup.** Your profile and messages live only in your browser.
  If you clear the site's data, they are gone, and nobody can recover them.
- **One profile per browser.** You can't use the same profile on two computers.
- **Whoever uses your browser can read everything.** The database is
  encrypted, but its key is stored in that same browser.
- **All channels of a server are open to all its members.** There are no
  private channels.
- **Someone who leaves or is removed keeps what they already received.**
- **The relay sees your IP address** and who connects to whom, but not what
  you say. Today it is the public relay of [iroh](https://iroh.computer), run
  by its makers. Your contacts don't see your IP.
- **Server and channel names and member lists** are not encrypted as strongly
  as messages.
- **You trust the website.** Like any web app, the page you load is the code
  that runs.

The full list, and how the encryption works, is in
[How friendzz works](docs/how-it-works.md). To report a vulnerability, see
[SECURITY.md](SECURITY.md): never use a public issue.

## Run it on your computer

You need Rust (stable), Node 24, pnpm 11, and a few tools to compile the node
to WebAssembly. [CONTRIBUTING.md](CONTRIBUTING.md#setting-up) has the exact
commands to install them.

```bash
git clone https://github.com/AlvaroDlhz/friendzz.git
cd friendzz
pnpm --dir app install
app/scripts/build-wasm.sh --dev   # the node, to WebAssembly
pnpm --dir app dev                # http://localhost:5173
```

The first build takes a while. To talk to yourself, open
`http://127.0.0.1:5173` too: each address is a different person.

## Help out

You don't need to know Rust, and you can write in English or Spanish.

- Start with a [`good first issue`](https://github.com/AlvaroDlhz/friendzz/labels/good%20first%20issue).
- Check a translation in your language.
- Tell us how it works in Firefox or Safari.
- Ask anything in [Discussions](https://github.com/AlvaroDlhz/friendzz/discussions).

[CONTRIBUTING.md](CONTRIBUTING.md) explains the rest. Everyone taking part
agrees to the [code of conduct](CODE_OF_CONDUCT.md).

## Licence

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
