# Security

## Reporting a vulnerability

Please do not open a public issue for a security problem. Report it privately on
GitHub instead: open the **Security** tab of this repository and choose
**Report a vulnerability**. Only the maintainer sees the report.

Useful things to include:

- the version (`kopermail --version`) and the operating system
- what an attacker can do, and what they need for it (a crafted mail, access to the
  same machine, a position on the network, ...)
- the steps to reproduce it, or a proof of concept

You get an answer within a week. When the problem is confirmed, a fixed release is
made and the advisory is published together with it. You are credited in the
advisory unless you ask not to be.

## Supported versions

Only the newest release gets security fixes. Kopermail is a small project with fast
releases, so please update before you report.

## What counts

Everything in this repository: the mail program, the TUI, the gateway (desktop and
Android), the installers and the update path. Examples are a mail that runs code or
reaches the network when it is opened, a way to read the stored passwords or tokens
of another user, or a way to get an unsigned update installed.

Problems in Outlook, Microsoft 365 or other mail servers themselves are not ours.
Report those to the vendor.

## How releases are protected

- Release builds run in GitHub Actions with actions pinned by commit, and every
  asset gets a sha256 sum and a signed build provenance
  (`gh attestation verify FILE -R bschelst/kopermail`).
- The copies from the Windows installers update themselves only with a package that
  is signed with the Kopermail release key. The key is not kept on GitHub.
- The theme gallery list is signed with the same key.
- The dependencies are checked with `cargo audit` at every change and once a week.
