use common::Payload;
use std::path::{Path, PathBuf};

pub fn write(dir: &Path, payload: &Payload) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let name = format!("{nanos}-{:x}.json", rand_suffix());
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec(payload)?)?;
    Ok(path)
}

pub fn list(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    out.sort();
    out
}

pub fn remove(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

fn rand_suffix() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Payload {
        Payload {
            routing_key: "ext1001@localhost".into(),
            subject: "s".into(),
            text: "t".into(),
            datetime: "2026-06-26T11:39:00Z".into(),
            audio: None,
        }
    }

    #[test]
    fn write_then_list_then_remove_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), &sample()).unwrap();
        let listed = list(dir.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0], p);

        let loaded: Payload = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(loaded, sample());

        remove(&p).unwrap();
        assert!(list(dir.path()).is_empty());
    }

    #[test]
    fn list_missing_dir_is_empty() {
        assert!(list(Path::new("/nonexistent/spool/xyz")).is_empty());
    }
}
