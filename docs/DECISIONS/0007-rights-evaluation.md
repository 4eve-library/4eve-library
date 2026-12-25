# ADR-0007: Rights evaluation is conservative, scoped and clock-aware

Status: accepted (2026-12-24)

**Decision.** Permissions are evaluated per action. Applicable records follow
most-specific-scope precedence (artifact, then edition, then work), so a public record for
one edition can never grant use of other bytes, even identical ones. Any disputed record
denies; unreviewed or unknown-basis records deny; territorial grants deny when the territory
is unknown. Time-limited grants require a consistent clock; expiry is checked against the
latest time ever observed (a persisted high-water mark), so moving the clock backward never
reopens expired access. Unrestricted grants work offline with an unknown clock.

**Alternatives.** A general policy language (OPA/Rego, Cedar): more expressive, but an
extra runtime on every node and in recovery tools; may be adopted behind the same interface.

**Consequences.** Some legitimate uses are denied until rights are clarified; every denial
carries a stable reason code and an explanation for the interface.
