# Security policy

## Reporting a vulnerability

Email **security@avenue4.dev** with a description of the issue, the version or commit you tested, and the steps to
reproduce it. Please do not open a public issue, pull request or discussion for a vulnerability before it is fixed.

Useful things to include:

- the component: the game engine, the mod runtime (native or WebAssembly sandbox), the mod package scanner
  (`avenue-scan`), the launcher and its updater, or the mod registry;
- a proof of concept (a save, a mod package, a `.dat` file or a request), if you have one;
- the impact you expect, for example code execution, sandbox escape, file access outside the game's folders, or an
  update or mod that bypasses signature checks.

## What happens next

- We acknowledge your report within **3 business days**.
- We confirm or rule out the issue, and tell you how we rate its severity, within **10 business days**.
- We aim to release a fix within **90 days** of the report, sooner for issues that are actively exploited, and keep
  you informed of progress.
- We credit you in the release notes when the fix ships, unless you ask us not to.

Please give us a reasonable chance to release a fix before you disclose the issue publicly. We will not take legal
action against research done in good faith that respects this policy, avoids harm to other players' data and
accounts, and does not degrade the registry or the update service.

## Supported versions

Security fixes are made for the latest release of Avenue and its launcher. Older releases are not patched; update to
the latest release to get a fix.

## Out of scope

- Vulnerabilities in SimCity 4 Deluxe itself or in third-party mods, unless Avenue makes them exploitable.
- Issues that need an already compromised machine or physical access.
- Reports from automated scanners without a demonstrated impact.
