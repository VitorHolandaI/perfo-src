//! `dist/README.md` is the only README the marketplace listing shows, and the
//! release publishes a much smaller tree than this repository. A link to
//! `docs/` or `Cargo.toml` reads fine here and resolves to nothing there.
//!
//! The published set is derived from `release.yml` rather than written down
//! twice, so changing the workflow's allowlist moves this test with it.

use std::collections::HashSet;
use std::path::Path;

const RELEASE_WORKFLOW: &str = ".github/workflows/release.yml";
const PUBLISHED_README: &str = "dist/README.md";

/// Every path the bundle manifest records a digest for.
///
/// Asks `scripts/published_files.py`, which is the one definition the release
/// workflow builds `bundle.json` from and `verify-release.yml` compares the
/// published tree against. Writing the set down a second time here is exactly
/// the mistake this test exists to catch: `ProcessDeadline.qml` and
/// `THIRD_PARTY_NOTICES.md` shipped with no digest before it existed, and
/// `HelperAnswer.qml` repeated it. The reviewer's evidence chain is
/// "bundle.json lists a matching SHA-256 for each published file", so a gap
/// there is a gap in the release's own provenance.
fn bundled_paths(repo: &Path) -> HashSet<String> {
    let output = std::process::Command::new("python3")
        .arg(repo.join("scripts/published_files.py"))
        .arg(repo)
        .output()
        .unwrap_or_else(|e| panic!("cannot run scripts/published_files.py: {e}"));
    assert!(
        output.status.success(),
        "scripts/published_files.py failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let listing = String::from_utf8(output.stdout).expect("the listing is utf-8");
    let bundled: HashSet<String> = listing
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(published, _source)| published.to_string())
        .collect();
    assert!(
        !bundled.is_empty(),
        "the published set came back empty; this test would then pass vacuously"
    );
    bundled
}

/// The `.qml` files at the repository root, which is what `*.qml` expands to
/// in the workflow's `cp` line.
fn qml_in_root(repo: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(repo).expect("cannot list the repository root");
    entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.ends_with(".qml"))
        .collect()
}

/// Every path the release workflow copies into the distribution repository.
///
/// Reads the two `cp` lines instead of hardcoding their arguments: the whole
/// point is to notice when that allowlist changes.
fn published_paths(repo: &Path) -> HashSet<String> {
    let workflow = std::fs::read_to_string(repo.join(RELEASE_WORKFLOW))
        .unwrap_or_else(|e| panic!("cannot read {RELEASE_WORKFLOW}: {e}"));
    let copy_line = workflow
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("cp -- ") && line.contains("manifest.json"))
        .unwrap_or_else(|| {
            panic!("no root `cp --` line in {RELEASE_WORKFLOW}; the allowlist moved")
        });

    let mut published = HashSet::new();
    for token in copy_line
        .trim_start_matches("cp -- ")
        .split_whitespace()
        .filter(|t| !t.contains("$DIST"))
    {
        if token == "*.qml" {
            published.extend(qml_in_root(repo));
        } else {
            published.insert(token.to_string());
        }
    }
    // dist/README.md lands as README.md, and the binary is copied separately.
    published.insert("README.md".to_string());
    published.insert("bin/perfo".to_string());
    published
}

/// Local paths the published README points at: markdown links and images, plus
/// file names in backticks, which read as references just as much as a link.
fn referenced_paths(readme: &str) -> Vec<String> {
    const FILE_SUFFIXES: [&str; 7] = [".md", ".json", ".png", ".qml", ".yml", ".toml", ".sh"];
    let mut found = Vec::new();

    for (i, _) in readme.match_indices("](") {
        let rest = &readme[i + 2..];
        let Some(end) = rest.find(')') else { continue };
        found.push(rest[..end].to_string());
    }
    for chunk in readme.split('`').skip(1).step_by(2) {
        if FILE_SUFFIXES.iter().any(|s| chunk.ends_with(s)) || chunk == "bin/perfo" {
            found.push(chunk.to_string());
        }
    }

    found.retain(|p| {
        !p.starts_with("http://")
            && !p.starts_with("https://")
            && !p.starts_with('#')
            && !p.starts_with('<')
            && !p.is_empty()
    });
    found.sort();
    found.dedup();
    found
}

#[test]
fn published_readme_only_points_at_published_files() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let published = published_paths(repo);
    let readme = std::fs::read_to_string(repo.join(PUBLISHED_README))
        .unwrap_or_else(|e| panic!("cannot read {PUBLISHED_README}: {e}"));

    let referenced = referenced_paths(&readme);
    assert!(
        !referenced.is_empty(),
        "parsed no references out of {PUBLISHED_README}; the parser is broken, not the README"
    );

    let dangling: Vec<&String> = referenced
        .iter()
        .filter(|p| !published.contains(p.as_str()))
        .collect();
    assert!(
        dangling.is_empty(),
        "{PUBLISHED_README} points at files the release does not publish: {dangling:?}\n\
         published set is {published:?}"
    );
}

#[test]
fn the_development_readme_is_not_the_published_one() {
    // They were the same file once, which is how the dead links got shipped.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dev = std::fs::read_to_string(repo.join("README.md")).expect("cannot read README.md");
    let published =
        std::fs::read_to_string(repo.join(PUBLISHED_README)).expect("cannot read dist/README.md");
    assert_ne!(dev, published);
}

#[test]
fn published_readme_documents_the_marketplace_install_command() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let readme =
        std::fs::read_to_string(repo.join(PUBLISHED_README)).expect("cannot read dist/README.md");
    assert!(
        readme.contains("omarchy plugin add https://github.com/VitorHolandaI/perfo.git --enable"),
        "the listing's only install path has to be in the README it shows"
    );
    // The listing carries a manual-setup override precisely because these
    // used to be the documented way in. They belong in the dev README.
    for manual in ["export PERFO_BIN", "mkdir -p \"$HOME/.config/omarchy"] {
        assert!(
            !readme.contains(manual),
            "{PUBLISHED_README} still documents a manual install step: {manual:?}"
        );
    }
}

/// The published set and the digest set have to be the same set. They are kept
/// in two places in one workflow, and nothing else notices when one moves.
#[test]
fn every_published_file_gets_a_digest_in_the_bundle() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut published = published_paths(repo);
    let mut bundled = bundled_paths(repo);

    // The binary is copied on its own line and recorded separately.
    published.remove("bin/perfo");
    bundled.remove("bin/perfo");
    // bundle.json cannot carry its own digest: it is written after the others
    // are hashed, and hashing it would change it.
    published.remove("bundle.json");

    let undigested: Vec<_> = published.difference(&bundled).cloned().collect();
    assert!(
        undigested.is_empty(),
        "published with no bundle.json digest: {undigested:?}"
    );

    let unpublished: Vec<_> = bundled.difference(&published).cloned().collect();
    assert!(
        unpublished.is_empty(),
        "bundle.json records a digest for files that are not published: {unpublished:?}"
    );
}
