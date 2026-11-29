# Contributing to Cipherline Mobile

Thanks for your interest. This repository holds the source of the native iPhone and Android apps and
their shared Rust core (see the [README](README.md)).

## Security issues: not here

If you've found a vulnerability in the app or the Cipherline service, **don't open an
issue.** Report it privately to [security@cipherline.chat](mailto:security@cipherline.chat).
See [SECURITY.md](SECURITY.md).

## Bugs and features

- **Bugs:** use the bug report template. Include the app version, your phone model and Android or iOS
  version, and the steps that cause it. Please don't include message content, keys, tokens or other
  people's usernames.
- **Features:** use the feature request template.
- **Code:** open an issue first for anything non-trivial. Build instructions are in the README. Run
  `cargo test --workspace --locked` for core changes. Keep cryptographic changes byte-compatible with the
  vectors in `test-vectors/`; never hand-edit those files.

## License of contributions

This repo is licensed under the [Apache License 2.0](LICENSE). Under section 5 of that
license, anything you intentionally submit for inclusion is provided under the same
license, unless you say otherwise.

## Code of conduct

Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
