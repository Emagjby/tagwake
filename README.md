# Tagwake

Tagwake is a terminal tool for deploying a Git commit to staging or production
over SSH. It pins the commit you review, uploads an archive of that commit, and
checks that the running service reports the same full SHA. During review, choose
an untagged deployment, a local tag, or a published tag. Tag creation follows
successful verification.

## Install

Install Tagwake from crates.io with Cargo.

```sh
cargo install tagwake
```

To install from a source checkout, run `cargo install --locked --path .`.

## Set up a worktree

Run `tagwake init` from inside the Git worktree you want to deploy.

```sh
tagwake init
```

Edit `.tagwake/config.toml` at the worktree root. For both staging and production,
set the SSH destination, an existing upload directory, and your deploy and
verification commands. Set `[tag_publishing].remote` to the Git remote you want
to publish release tags to.

Tagwake needs Git, an SSH client, and non-interactive SSH access with a trusted
host key. Your server commands install and activate the release and verify the
SHA the service is actually serving. The [server contract](docs/server-contract.md)
describes the command arguments and includes working examples you can adapt.

## Deploy

Open the TUI with `tagwake` from a terminal inside the configured worktree.

1. Select staging or production. Tagwake starts with `HEAD`. Press `e` to enter
   a different Git revision.
2. Press <kbd>Enter</kbd> for an untagged deployment or `t` for a tagged release.
   For a tagged release, choose a version bump from the highest reachable tag
   or enter an explicit version. Then choose local-only or publish.
3. Review the pinned SHA and release plan. Press `d` to deploy. Production also
   asks for confirmation with `y`.

The archive contains the pinned commit. Uncommitted worktree changes are excluded.
Verification failures show the verifier's diagnostics and skip tag creation.
If publishing fails after verification, the result shows how to check the local
tag and retry that tag push without redeploying.

## Contributing

See the [contribution guide](CONTRIBUTING.md) for build and test commands and
how to report bugs. Follow the [code of conduct](CODE_OF_CONDUCT.md) and report
vulnerabilities through the [security policy](SECURITY.md).

## License

Tagwake is available under the [MIT License](LICENSE).
