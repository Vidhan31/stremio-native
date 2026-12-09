//! Build script for `client-core`.

fn normalize_build_version(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric()))
    .then(|| value.chars().take(12).collect())
}

fn build_version() -> String {
    ["STREMIO_BUILD_VERSION", "GITHUB_SHA", "CI_COMMIT_SHA"]
        .into_iter()
        .find_map(|name| {
            std::env::var(name)
                .ok()
                .and_then(|value| normalize_build_version(&value))
        })
        .or_else(|| {
            std::process::Command::new("git")
                .args(["rev-parse", "--short=12", "HEAD"])
                .current_dir("..")
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .and_then(|value| normalize_build_version(&value))
        })
        .unwrap_or_else(|| "development".to_owned())
}

fn main() {
    println!("cargo:rerun-if-env-changed=STREMIO_BUILD_VERSION");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=CI_COMMIT_SHA");
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rustc-env=STREMIO_BUILD_VERSION={}", build_version());
}
