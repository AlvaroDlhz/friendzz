<!-- Thanks for contributing! You can write in English or Spanish. -->

## What does this change?

<!-- A short description, and the issue it closes. -->

Closes #

## How did you test it?

<!-- Which browser and system, how many nodes, what you tried. -->

## Screenshots

<!-- For any visible change. Delete this section if there's none. -->

## Checklist

- [ ] `cargo test -p friendzz-core` and `pnpm --dir app check` pass.
- [ ] New interface text is translated (`pnpm --dir app i18n`).
- [ ] Old versions keep working: new `Payload`/`Msg` types are only added at the end, and `PROTO_VERSION` is bumped if I added one.
- [ ] No new cryptography, telemetry or calls to outside services.
- [ ] It works in Chrome or Edge on a computer.
