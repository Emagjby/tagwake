use std::io;
use std::path::Path;

use super::git_output;

/// Returns the highest canonical version tag reachable from the pinned commit.
/// Returns `None` if no local tag in that history has a canonical version name.
pub fn latest_version_tag(worktree_root: &Path, full_sha: &str) -> io::Result<Option<String>> {
    if !matches!(full_sha.len(), 40 | 64) || !full_sha.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Version lookup requires the full Git commit SHA.",
        ));
    }

    // Git peels annotated tags to commits when applying the reachability filter.
    let output = git_output(
        worktree_root,
        &[
            "for-each-ref",
            &format!("--merged={full_sha}"),
            "--format=%(refname:lstrip=2)",
            "refs/tags",
        ],
    )?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not list version tags reachable from Git commit {full_sha}.\n{}",
            String::from_utf8_lossy(&output.stderr).trim_end(),
        )));
    }

    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|tag| Some((version_key(tag)?, tag)))
        .max_by_key(|&(key, _)| key)
        .map(|(_, tag)| tag.to_owned()))
}

fn version_key(tag: &str) -> Option<[(usize, &str); 3]> {
    let mut parts = tag.strip_prefix('v')?.splitn(3, '.');
    let components = [parts.next()?, parts.next()?, parts.next()?];
    if !components.iter().all(|part| {
        !part.is_empty()
            && (part.len() == 1 || !part.starts_with('0'))
            && part.bytes().all(|byte| byte.is_ascii_digit())
    }) {
        return None;
    }

    // Canonical decimals compare numerically by length, then by digit order.
    Some(components.map(|part| (part.len(), part)))
}
