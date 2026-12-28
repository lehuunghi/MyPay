# Contributing

Thank you for helping. Bug reports, bank reports and pull requests are all useful.

## Set up

1. Install the build tools listed in [Building it yourself](docs/installation.md#building-it-yourself).
2. Review the [API guide](docs/api.md) and [bank setup](docs/banks.md) before changing integrations.
3. Copy `.env.example` to `.env` and run `cargo run`. Turn on **Simulator** in **Settings** on the dashboard to work without a bank.

## Checks

Run these before opening a pull request:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The browser tests need Chrome or Chromium. For the npm package, build `mypay` first:

```bash
cargo build
cd npm && MYPAY_BINARY=../target/debug/mypay npm test
```

CI runs the same checks and also looks at the scripts, links between documents, sample shops, Docker image, and the security advisories and licenses of the libraries. A new library with a license that is not in [deny.toml](deny.toml) fails the check.

## Pull requests

- Solve one thing per pull request. New logic needs a test.
- Write commit messages in the [Conventional Commits](https://www.conventionalcommits.org) style, for example `fix(vcb): keep the session after a timeout`.
- For a gateway change, say whether you tried it with a real account.
- Use made-up test data only. Never commit a real password, token, cookie, account number or transaction.
- Update the docs and [CHANGELOG.md](CHANGELOG.md) when users will notice the change.

Code, comments, docs and messages are in English. The README and the guides also exist in Vietnamese (`README.md` and `docs/vi/`); when you change one language, change the other too. Some strings in `src/gates/` are Vietnamese on purpose: they are matched against text on the banks' pages, so do not translate them.

Security problems do not belong in public issues. See [SECURITY.md](SECURITY.md).

By contributing, you agree that your work is licensed under the [Apache License 2.0](LICENSE).
