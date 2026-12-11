# Contributing to Tagwake

Bug reports, documentation fixes, and pull requests are welcome.

## Report a problem

Open an issue with the Tagwake version or commit, operating system, Git version,
steps to reproduce, and the result you expected. For a TUI issue, include the
terminal and which keys you pressed. For a deployment issue, include the failed
stage and relevant diagnostics.

Redact credentials, tokens, private URLs, production hostnames, and any sensitive
configuration. Report security issues through the [security policy](SECURITY.md).

## Develop locally

From a source checkout, use stable Rust and Git to build and test.

```sh
cargo build --locked
cargo test --locked
sh examples/server/smoke-test.sh
```

The server smoke test uses local files. For manual TUI testing, create a
configuration in a disposable Git worktree with `tagwake init` and use test
targets. See the [server contract](docs/server-contract.md) for the hooks.

For a pull request, describe the problem, the change, and how you checked it.
Include a screenshot or a short terminal recording when the change affects the
TUI. Larger changes benefit from a short issue first so the intended behavior is
clear.
