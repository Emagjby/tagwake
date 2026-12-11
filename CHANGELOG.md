# Changelog

## v0.1.0

- Set up worktree configuration with `tagwake init`.
- Review and deploy a pinned Git commit to staging or production over SSH.
- Verify that the running service reports the pinned SHA before creating a
  local release tag or pushing it to the configured remote.
- Show a tag-only retry command when verification succeeds and publishing
  fails.
