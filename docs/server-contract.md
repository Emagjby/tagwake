# Tagwake server contract

Tagwake archives the pinned Git commit, uploads the tar file over SSH, runs the
environment's deploy command, and then runs its verifier. The server commands
own release installation, activation, and service checks.

## Command inputs and exit status

Both commands run from the SSH session's initial directory on the selected
host. Use absolute paths for scripts unless you control that directory. The SSH
account needs non-interactive authentication, a trusted host key, and write
access to the existing `remote_directory`. Tagwake puts the tar file in a
per-attempt subdirectory of `remote_directory`.

| Command          | Arguments appended by Tagwake, in order                       | Exit status                                                                                                                                      |
| ---------------- | ------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `deploy_command` | Uploaded tar path on the server, then the pinned full Git SHA | Exit `0` once the release has been installed and activated. Exit nonzero if any required step fails.                                             |
| `verify_command` | Expected full Git SHA                                         | Exit `0` only if the running service reports that exact SHA. Exit nonzero if it reports a different SHA or the served SHA cannot be established. |

Tagwake appends these as separate shell-quoted arguments after any fixed
arguments in the command string. Quote them again when forwarding them inside
a script. The SHA is the full object ID, such as a 40-character SHA-1 or
64-character SHA-256 ID.

The verifier should obtain the actual SHA from the running service, for example
from a version endpoint that reads the running build's release metadata. The
example verifier prints the observed SHA on stdout whenever it can read a valid
value. Tagwake uses the exit status to decide whether the deployment is
**Verified** or **Unverified**. It captures stdout and stderr for diagnostics.
Write a short failure explanation to stderr and include both expected and
observed SHAs on a mismatch. Tagwake skips verification if deploy exits
nonzero.

## Staging

Run `tagwake init` from inside your Git worktree to create `.tagwake/config.toml`.
Replace the example settings with your deployment targets and server commands.
The [starter configuration](../examples/config.toml) includes staging, production,
and the required `[tag_publishing]` section.

```toml
[staging]
ssh_destination = "deploy@staging.example.com"
remote_directory = "/srv/tagwake/staging"
deploy_command = "sh /opt/tagwake/bin/deploy.sh staging"
verify_command = "sh /opt/tagwake/bin/verify.sh staging"
```

On the staging host, place [deploy.sh](../examples/server/deploy.sh) and
[verify.sh](../examples/server/verify.sh) in `/opt/tagwake/bin`. Install the
following executable hooks under that directory. Replace the illustrative
release command and version endpoint with your project's staging equivalents.

```sh
#!/bin/sh
# /opt/tagwake/bin/hooks/staging/deploy
# Project step: install the archive, record its SHA, and activate staging.
exec /opt/myapp/bin/release-staging "$1" "$2"
```

```sh
#!/bin/sh
# /opt/tagwake/bin/hooks/staging/served-sha
# Project check: query staging. The response body contains one full SHA.
exec curl --fail --silent --show-error --max-time 10 https://staging.myapp.example/version
```

## Production

```toml
[production]
ssh_destination = "deploy@production.example.com"
remote_directory = "/srv/tagwake/production"
deploy_command = "sh /opt/tagwake/bin/deploy.sh production"
verify_command = "sh /opt/tagwake/bin/verify.sh production"
```

Install the same wrappers on the production host with these production hooks.
Replace the examples with the production rollout command and the check for
the service receiving production traffic. In a rollout across several
instances, the project check should succeed only when the instances serving
traffic agree on the reported SHA.

```sh
#!/bin/sh
# /opt/tagwake/bin/hooks/production/deploy
# Project step: promote the release and complete the production rollout.
exec /opt/myapp/bin/release-production "$1" "$2"
```

```sh
#!/bin/sh
# /opt/tagwake/bin/hooks/production/served-sha
# Project check: query the production service. Adapt this for your rollout.
exec curl --fail --silent --show-error --max-time 10 https://myapp.example/version
```

The deploy wrapper passes the archive path and SHA to the selected hook and
returns its exit status. The verifier calls its served-SHA hook with zero
arguments. Each served-SHA hook should print one full lowercase SHA on stdout
and exit nonzero if it cannot determine the version.

## Local smoke test

Run this from the repository root.

```sh
sh examples/server/smoke-test.sh
```

The test runs both sets of wrapper commands with a tar file and temporary
fixture hooks. It checks that deploy accepts the archive path and full SHA,
then simulates a service serving the expected SHA, an older SHA, and an
unavailable SHA. A match exits `0` and prints the served SHA. A mismatch still
prints the actual SHA, reports the expected and actual values on stderr, and
exits `65`. An unavailable SHA exits `69`. The fixture uses local files only
and makes no SSH or HTTP requests.
