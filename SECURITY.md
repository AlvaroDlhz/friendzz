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
- which browser and system you used,
- the steps to reproduce it, or a proof of concept.

## What to expect

- An acknowledgement within a few days.
- An assessment and a plan, kept private while it's being fixed.
- A fix on the website, then a public advisory crediting you (unless you'd
  rather stay anonymous).

This is a volunteer, non-commercial project: there is no bug bounty.

## Scope

Everything in this repository: the node (`crates/`), the interface
(`app/`) and its deployment configuration.

[How friendzz works](docs/how-it-works.md#known-limitations) lists the **known
limitations** (for example, server and channel names are not encrypted per
message, and a member who is removed keeps everything they had already
received). Those are documented design limits, not vulnerabilities, although
ideas to fix them are welcome as regular issues.

## Supported versions

Only the version published at <https://friendzz-gamma.vercel.app> gets security
fixes; reloading the page is enough to get the latest one.

The old app for Windows and Linux (up to 0.5.1) is no longer maintained:
installed copies won't receive any more updates, security fixes included.
