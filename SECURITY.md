# Security Policy

Cipherline is an end-to-end encrypted messaging platform with real-time calling. This repository
contains the native phone clients (shared Rust core, Android, iOS). This document explains how to
report a vulnerability and what you can expect from us. It follows the policy of the main Cipherline
project so the two stay consistent.

## Reporting a vulnerability

**Please report security issues privately to [security@cipherline.chat](mailto:security@cipherline.chat).**

Do **not** open a public issue, pull request, or discussion for a security vulnerability. That exposes
other users before a fix is available.

A good report includes:

- A clear description of the issue and its security impact.
- Step-by-step reproduction instructions (and a proof-of-concept if you have one).
- The affected component and version or commit (Rust core crate, Android, iOS).
- Your assessment of severity, and any suggested remediation.

If you would like to encrypt your report, request our PGP key in an initial (contentless) email and we
will respond with it.

## Our commitment to you

- **Acknowledgement within 48 hours** of your report.
- **An initial assessment within 5 business days**, including a severity rating and expected
  remediation timeline.
- We will keep you updated while we work the issue and tell you when it is fixed.
- With your permission, we will **credit you** in the release notes once the fix ships. We do not
  currently operate a paid bug-bounty program, but may offer rewards at our discretion for high-impact
  reports.

## Safe harbor

We will **not pursue or support legal action** against researchers who, in good faith:

- Make a genuine effort to avoid privacy violations, data destruction, service degradation, and
  disruption to others while researching.
- Only interact with accounts they own or have explicit permission to test.
- Give us a reasonable opportunity to remediate before any public disclosure.
- Do not exfiltrate, retain, or share user data, and delete any incidentally-obtained data once it is no
  longer needed for the report.

Activity consistent with this policy is considered authorized, and we will work with you to understand
and resolve the issue quickly.

## Coordinated disclosure

We ask that you give us a reasonable window to remediate before public disclosure. **90 days** is our
default, and we are happy to coordinate timing with you, especially for issues that are being actively
exploited or that affect users at large.

## Scope

**In scope**

- The Rust core in `core/` (cryptography, local encrypted storage, networking, sync).
- The Android and iOS apps in `android/` and `ios/`.
- Anything that causes the server to learn plaintext content it should never see, or that breaks the
  confidentiality or integrity guarantees of the end-to-end encryption.
- Authentication, authorization, account-takeover, and privilege-escalation issues in the client.

**Out of scope**

- Volumetric denial-of-service or resource-exhaustion attacks.
- Social engineering, phishing, or physical attacks against staff or users.
- Findings that require a fully compromised, rooted, or physically accessed device already under the
  attacker's control.
- Missing security headers or best-practice warnings with no demonstrated impact.
- Reports from automated scanners without a working, demonstrated exploit.
- Server-side findings: report those to the same address and we will route them, but the server is not
  in this repository.

### Known by design (not vulnerabilities)

- **The client attestation secret is extractable from the binary.** Attestation is a deterrence layer,
  not access control. Every entitlement is enforced server-side and independently.
- **The server cannot read message or file content.** That is the design goal. Reports showing the
  server *can* recover plaintext are very much in scope.

## Supported versions

Cipherline ships a single rolling release. Security fixes land in the latest version, which is what we
support. Please make sure you are on the current release before reporting.

Thank you for helping keep Cipherline and its users safe.
