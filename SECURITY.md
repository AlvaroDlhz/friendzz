# Security policy

friendzz is built to keep conversations private, so security reports are the
most valuable ones we get. Thank you for taking the time.

## Reporting a vulnerability

**Do not open a public issue.** Report it privately through GitHub:
go to the repository's **Security** tab and choose **Report a vulnerability**
([direct link](https://github.com/AlvaroDlhz/friendzz/security/advisories/new)).

Please include:

- what an attacker could do (read messages, impersonate someone, crash a
  node, find out someone's IP, …),
- which version and platform (desktop or browser),
- the steps to reproduce it, or a proof of concept.

## What to expect

- An acknowledgement within a few days.
- An assessment and a plan, kept private while it's being fixed.
- A fixed release, then a public advisory crediting you (unless you'd rather
  stay anonymous).

This is a volunteer, non-commercial project: there is no bug bounty.

## Scope

Everything in this repository: the node (`crates/`), the desktop app, the
browser version and its deployment configuration.

The [README](README.md) lists **known limitations** (for example, server and
channel names are not encrypted per message, and there is no way to remove a
member). Those are documented design limits, not vulnerabilities, although
ideas to fix them are welcome as regular issues.

## Supported versions

Only the latest release gets security fixes. The desktop app updates itself,
and the browser version always serves the latest one.
