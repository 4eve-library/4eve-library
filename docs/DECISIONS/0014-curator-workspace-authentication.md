# ADR-0014: A loopback-only web curator workspace with one-time codes from the CLI

Status: accepted (2026-12-24)

**Context.** Curators need a workspace in the browser for the routine work of a collection:
the review queue, release previews and publication, proposals, rights cases, custody and the
audit log (UX-09). Privileged actions must be scoped by role, need reauthentication and leave
an audit trail, and administration stays on the local machine (SEC-03). Every rule already
exists in the storage layer and is exercised through the CLI; a second permission model would
drift from it. A password or account database on each node would be one more secret to
protect, back up and recover, contrary to the project's preference for few, well-understood
secrets.

**Decision.**

* The workspace is an optional part of the node, `4eve serve --admin --root <workspace>`,
  under `/api/v1/admin`. Without `--admin` every route answers `ADMIN_DISABLED` (404) and the
  page explains how to enable it.
* **Loopback only, always.** The connecting peer must be a loopback address, even when the
  node serves readers on the network with `--allow-remote`. Requests carrying proxy headers
  (`Forwarded`, `X-Forwarded-For`, `X-Forwarded-Host`, `X-Real-IP`) are refused
  (`ADMIN_LOOPBACK_ONLY`, 403), so a reverse proxy cannot expose the workspace by accident.
  The node's host allow-list and same-origin checks apply as for every route.
* **No passwords.** A curator signs in with a one-time code issued on the same machine:
  `4eve admin code --as <identity>`. Anyone who can run that command can already act as the
  identity through the CLI, because the identity's signing key is in the workspace; the web
  adds an interface, not authority. Codes carry 80 random bits, last 10 minutes, are stored
  only as SHA-256 digests and are spent on first presentation, including a presentation for
  another identity. Wrong codes are limited to 10 per minute per node and recorded
  (`admin.code.refused`, with the reason but never the code).
* **Sessions.** A 256-bit token in an `HttpOnly`, `SameSite=Strict` cookie restricted to
  `/api/v1/admin`, stored as a digest. A session ends after 30 minutes without activity, 8
  hours after sign-in, at sign-out, by the operator (`4eve admin end`, which also withdraws the
  identity's unused codes), or as soon as its identity holds no role.
* **Forgery protection.** Every write carries the session's anti-forgery token in
  `x-4eve-csrf` (compared in constant time), in addition to the cookie's `SameSite=Strict`
  and the node's same-origin rule.
* **Reauthentication for critical actions.** Publishing a release, signing or discarding a
  proposal, deciding a rights case, withdrawing an edition, changing custodians or the
  threshold, handing off, revoking a key and delegating need a fresh code for the session's
  own identity (`x-4eve-confirm`) unless one was given within the confirmation
  window (300 seconds by default; `--admin-confirm-window 0` asks for every action). The
  interface states the consequences before asking.
* **One set of rules.** Each route calls the same storage function as the CLI command, so
  roles, collection scope, separation of duties, thresholds, delegations, rights evaluation,
  space reservation and the workspace lease apply unchanged; signing uses the identity's key
  in the workspace exactly as the CLI does. Every write records `admin.request` with the
  route, the session and the outcome.
* **Immediate effect.** After a release the node reopens the collection's published copy,
  authenticates it against the node's trust and serves it without a restart; a release that
  fails to authenticate is reported and the previous one stays served.

**Consequences.**

* No new credential store, offline operation, and one permission model tested once.
* The workspace is usable only on the computer that holds the workspace. Curators elsewhere
  use the CLI on that computer, or sign proposals on their own devices
  (`docs/CURATOR.md` §7). A tunnel that authenticates the person to the machine first (for
  example SSH port forwarding) keeps the loopback property, but the project does not test it.
* Someone using the curator's operating-system account can act as the curator, exactly as with
  the CLI and its key files; keystore and hardware-token support remains planned.
* A malicious browser extension can act within an open session; short sessions and the code
  required for critical actions bound what it can do without the curator.
* The wrong-code limit is kept in memory and resets when the node restarts. The 80-bit code
  space makes guessing within a code's 10 minutes impractical regardless.
* Policy drafts are not critical: they take effect only through a signed release, which is.
* Creating identities, successor collections, corrections, editorial selections, registering
  cases from report files, appeals, partner notifications, redaction and offline signing stay
  in the CLI.

**Alternatives considered.**

* *Passwords or TOTP secrets in the workspace:* a second secret per curator to protect and
  recover, with no gain over the key files already present. Rejected.
* *WebAuthn passkeys:* strong and phishing-resistant (and available on localhost), but they
  need a registration ceremony per browser that still has to start from the CLI. Deferred; the
  one-time code would remain the bootstrap and the fallback.
* *Signing in the browser with keys kept in the browser profile:* moves signing keys into
  storage that browsers may evict and extensions may reach. Rejected.
* *Administration over the network with TLS and accounts:* a much larger attack surface for a
  small, mostly offline deployment. Rejected; reading over the network remains available.
