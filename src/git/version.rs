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
        .filter(|tag| tag.starts_with('v'))
        .filter_map(ReleaseVersion::parse)
        .max_by_key(|version| version.sort_key())
        .map(|version| version.tag()))
}

/// A release version with three canonical decimal components.
pub struct ReleaseVersion<'a>([&'a str; 3]);

impl<'a> ReleaseVersion<'a> {
    /// Parses MAJOR.MINOR.PATCH with an optional lowercase v prefix.
    pub fn parse(input: &'a str) -> Option<Self> {
        let mut parts = input.strip_prefix('v').unwrap_or(input).splitn(3, '.');
        let components = [parts.next()?, parts.next()?, parts.next()?];
        components
            .iter()
            .all(|part| {
                !part.is_empty()
                    && (part.len() == 1 || !part.starts_with('0'))
                    && part.bytes().all(|byte| byte.is_ascii_digit())
            })
            .then_some(Self(components))
    }

    pub fn tag(&self) -> String {
        let [major, minor, patch] = self.0;
        format!("v{major}.{minor}.{patch}")
    }

    /// Returns the next major, minor, and patch tags, in that order.
    pub fn bump_tags(&self) -> [String; 3] {
        let [major, minor, patch] = self.0;
        [
            format!("v{}.0.0", increment(major)),
            format!("v{major}.{}.0", increment(minor)),
            format!("v{major}.{minor}.{}", increment(patch)),
        ]
    }

    fn sort_key(&self) -> [(usize, &'a str); 3] {
        // Canonical decimals compare numerically by length, then by digit order.
        self.0.map(|part| (part.len(), part))
    }
}

fn increment(digits: &str) -> String {
    let prefix = digits.trim_end_matches('9');
    let zeros = "0".repeat(digits.len() - prefix.len());
    match prefix.bytes().last() {
        Some(last) => {
            let leading = &prefix[..prefix.len() - 1];
            let next_digit = char::from(last + 1);
            format!("{leading}{next_digit}{zeros}")
        }
        None => format!("1{zeros}"),
    }
}
