use crate::{FileSource, SourceError, WalkDir};

/// Reads from the local filesystem.
#[derive(Clone, Copy, Debug, Default)]
pub struct FsSource;

fn failed(e: std::io::Error) -> SourceError {
    match e.kind() {
        std::io::ErrorKind::NotFound => SourceError::NotFound,
        _ => SourceError::Other(e.to_string()),
    }
}

impl FileSource for FsSource {
    fn read(&self, path: &str) -> Result<String, SourceError> {
        std::fs::read_to_string(path).map_err(failed)
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, SourceError> {
        std::fs::read(path).map_err(failed)
    }

    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        // Python's glob never lets a wildcard match a leading dot.
        let opts = glob::MatchOptions {
            require_literal_leading_dot: true,
            ..glob::MatchOptions::new()
        };
        let paths =
            glob::glob_with(pattern, opts).map_err(|e| SourceError::Other(e.to_string()))?;
        let mut out = Vec::new();
        for p in paths {
            let p = p.map_err(|e| SourceError::Other(e.to_string()))?;
            out.push(p.to_string_lossy().into_owned());
        }
        // Python returns directory order, which the OS does not define. Sorted
        // is the only reproducible choice; see docs/deviations.md.
        out.sort();
        Ok(out)
    }

    fn exists(&self, path: &str) -> bool {
        std::path::Path::new(path).exists()
    }

    fn walk(&self, top: &str) -> Result<Vec<WalkDir>, SourceError> {
        let mut out = Vec::new();
        if std::path::Path::new(top).is_dir() {
            walk_into(top.to_owned(), &mut out);
        }
        Ok(out)
    }
}

/// `os.walk` ignores directories it can't list, and (following links)
/// counts a link to a directory as a directory.
fn walk_into(root: String, out: &mut Vec<WalkDir>) {
    let Ok(read) = std::fs::read_dir(&root) else {
        return;
    };
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            dirs.push(name);
        } else {
            files.push(name);
        }
    }
    dirs.sort();
    files.sort();
    let below: Vec<String> = dirs.iter().map(|d| format!("{root}/{d}")).collect();
    out.push(WalkDir { root, dirs, files });
    for d in below {
        walk_into(d, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deviation 1 in docs/deviations.md (sorted), plus Python's rules for
    /// hidden files and literal paths. Checked against Python 3.2.3.
    #[test]
    fn glob_like_python() {
        let dir = std::env::temp_dir().join(format!("adzuki-glob-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("j/.git")).unwrap();
        for name in [
            "2026.bean",
            "2024.bean",
            "2025.bean",
            "notes.txt",
            ".hidden.bean",
            "._2024.bean",
            ".git/x.bean",
        ] {
            std::fs::write(dir.join("j").join(name), "").unwrap();
        }
        let base = dir.to_string_lossy().into_owned();
        let names = |pattern: &str| -> Vec<String> {
            let got = FsSource.glob(&format!("{base}/{pattern}")).unwrap();
            got.iter().map(|p| p[base.len() + 1..].to_owned()).collect()
        };
        let star = names("j/*.bean");
        let recursive = names("**/*.bean");
        let literal = names("j/2025.bean");
        let missing = names("j/gone.bean");
        let hidden_literal = names("j/.hidden.bean");
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(star, ["j/2024.bean", "j/2025.bean", "j/2026.bean"]);
        assert_eq!(recursive, ["j/2024.bean", "j/2025.bean", "j/2026.bean"]);
        assert_eq!(literal, ["j/2025.bean"]);
        assert!(missing.is_empty());
        assert_eq!(hidden_literal, ["j/.hidden.bean"]);
    }
}
