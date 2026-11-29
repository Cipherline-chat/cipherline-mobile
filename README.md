<div align="center">
  <img src=".github/assets/banner.png" alt="Cipherline — end-to-end encrypted messaging & calling" width="100%" />
</div>

<br/>

<div align="center">

**Cipherline for iPhone and Android: end-to-end encrypted messaging and calling.**

[Website](https://cipherline.chat) · [Security](https://cipherline.chat/security) · [Report a vulnerability](SECURITY.md)

[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/Cipherline-chat/cipherline-mobile/badge)](https://scorecard.dev/viewer/?uri=github.com/Cipherline-chat/cipherline-mobile)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

</div>

---

# Cipherline native mobile apps

This is the source of the native [Cipherline](https://cipherline.chat) phone apps (version in [`VERSION`](VERSION)):
a **SwiftUI** app for iOS and a **Jetpack Compose** app for Android, both on top of **one shared Rust core**.
The core owns everything that matters for privacy and correctness (cryptography, the encrypted local database,
networking, sync, link previews, call audio processing); the two apps are thin, native user interfaces over it,
connected through [UniFFI](https://mozilla.github.io/uniffi-rs/) bindings.

The server is not in this repository. It is a relay for ciphertext and event routing.

> **The previous contents of this repository** (a placeholder README, license and community files; no app source was
> ever published here before) are preserved at the tag
> [`pre-source-placeholder`](../../tree/pre-source-placeholder).

## Encryption in brief

Message and file content is encrypted on your device before it is sent; the server relays ciphertext and cannot
read it. As implemented in `core/cl-crypto`:

- **Messages:** per-device fan-out. Each message gets a random AES-256-GCM content key, wrapped for every recipient
  device with a key derived from an ephemeral **X25519** exchange and **HKDF-SHA256**; the content is sealed with
  **AES-256-GCM** and signed with **Ed25519** (verified after decryption against the sender identity inside the
  plaintext). One-time prekeys give forward secrecy for new sessions. Byte formats are shared with the desktop client
  and pinned by the test vectors in `test-vectors/`.
- **Files and backups:** AES-256-GCM. Backup containers derive their key from a user secret with PBKDF2.
- **At rest:** the local message store is an encrypted SQLite database (SQLCipher); keys live in the platform
  keystore (iOS Keychain, Android Keystore).
- **No custom primitives:** the cryptography uses the RustCrypto and dalek crates.

What the server can still see (who you are connected with, when, and sizes) is listed honestly at
[cipherline.chat/security](https://cipherline.chat/security). Report vulnerabilities as described in
[SECURITY.md](SECURITY.md).

## Layout

| Path | What |
|---|---|
| `core/` | Rust workspace: `cl-crypto` (E2EE, backups, key handling), `cl-store` (SQLCipher store), `cl-net` (HTTP/WebSocket client), `cl-sync` (accounts, messaging, sync engine), `cl-near` (nearby / proximity transfer), `cl-unfurl` (link previews), `cl-audio` and `cl-audio-ffi` (call audio processing), `cl-ffi` (UniFFI bindings used by both apps) |
| `android/` | Android app (Kotlin, Jetpack Compose), Gradle build |
| `ios/` | iOS app (Swift, SwiftUI); the Xcode project is generated from `ios/project.yml` with XcodeGen. `ios/Vendor/LiveKit` is a patched copy of LiveKit's Swift SDK (Apache-2.0) |
| `tools/cl-cli` | A command-line peer built on the core, used for testing |
| `test-vectors/`, `oracle/` | Cross-implementation test vectors and the scripts that produce and check them |
| `design/` | Design tokens, icons and fonts |
| `scripts/` | Build scripts |

## Building

You need a stable Rust toolchain (edition 2021).

### Rust core

```bash
cargo test --workspace --locked
```

### Android

Prerequisites: Android SDK with NDK `27.1.12297006`, JDK 17+, `cargo install cargo-ndk`, and the Rust Android targets
`x86_64-linux-android` and `aarch64-linux-android`. Set `ANDROID_HOME`.

The app uses Firebase Cloud Messaging for push wake-ups (never for content). Create your own Firebase project,
register the application id, and put its `google-services.json` at `android/app/google-services.json`
(git-ignored, never commit it). If you build a fork, change the application id and register that one.

```bash
bash scripts/build-android.sh                  # dev backend (emulator reaches your dev stack on 10.0.2.2)
CL_ENV=staging bash scripts/build-android.sh   # api-staging.cipherline.chat
CL_ENV=prod    bash scripts/build-android.sh   # api.cipherline.chat
```

The script builds the core for each ABI, regenerates the Kotlin bindings, then runs `./gradlew assembleRelease`.
Release signing comes from `CL_UPLOAD_STORE_FILE`, `CL_UPLOAD_STORE_PASSWORD` and `CL_UPLOAD_KEY_ALIAS`; without them
the debug key signs. A Gradle check (`verifyEnvIsolation`) fails the build if an APK mixes development and real-server
settings.

### iOS

Prerequisites: a Mac with Xcode, [XcodeGen](https://github.com/yonaskolb/XcodeGen), and the Rust targets
`aarch64-apple-ios` and `aarch64-apple-ios-sim`.

```bash
bash scripts/build-ios.sh        # builds the core, Swift bindings and ios/Generated/ClCore.xcframework
cd ios && xcodegen generate      # writes Cipherline.xcodeproj
```

Then open `ios/Cipherline.xcodeproj`. Signing is yours to configure: `ios/project.yml` names the maintainers'
`DEVELOPMENT_TEAM`, so change it (and the bundle ids) to your own team. The version comes from `VERSION` and
`ios/Config/Version.xcconfig`.

### Secrets that are not in this repository

Official builds are given a few values by the release job; builds from this source run without them:

| Variable | Used for | Without it |
|---|---|---|
| `CL_ATTEST_SECRET` | Client attestation header of official builds (deterrence only; the server enforces everything independently) | no header |
| `CL_KLIPY_API_KEY` | GIF search (your own KLIPY key) | GIF search is off |
| `CL_TURNSTILE_SITE_KEY` | Cloudflare Turnstile on sign-up | not shown |
| upload key variables, `google-services.json` | Release signing and push | see above |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md). This project is licensed under
the [Apache License 2.0](LICENSE); third-party licences are listed in
`android/app/src/main/assets/licenses.txt` and `ios/Cipherline/licenses.txt`.

---

<div align="center">
<sub>Cipherline — encrypted chat for your people.</sub>
</div>
