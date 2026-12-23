//! Directories a new session can be started in: where Claude Code has been used
//! before, plus the configured project roots.

use crate::{
    claude,
    config::{self, Config},
};
use anyhow::{Result, bail};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// The working directory recorded in a transcript.
fn transcript_cwd(path: &Path) -> Option<PathBuf> {
    let mut head = vec![0u8; 256 * 1024];
    let n = fs::File::open(path).ok()?.read(&mut head).ok()?;
    let text = String::from_utf8_lossy(&head[..n]);
    let start = text.find("\"cwd\":")? + 6;
    let mut values = serde_json::Deserializer::from_str(&text[start..]).into_iter::<String>();
    values.next()?.ok().map(PathBuf::from)
}

/// When the latest conversation of a directory was written: the one
/// `claude --continue` picks up there. None when the directory has none.
pub fn last_conversation(dir: &Path) -> Option<SystemTime> {
    let dir = dir.canonicalize().unwrap_or(dir.to_path_buf());
    let project = claude::claude_dir()
        .join("projects")
        .join(claude::slug(&dir.to_string_lossy()));
    fs::read_dir(project)
        .ok()?
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|f| {
            let meta = f.metadata().ok()?;
            (meta.len() > 0).then(|| meta.modified().ok())?
        })
        .max()
}

/// The transcript of the conversation `claude --continue` goes on with in `dir`.
pub fn last_transcript(dir: &Path) -> Option<PathBuf> {
    let dir = dir.canonicalize().unwrap_or(dir.to_path_buf());
    let project = claude::claude_dir()
        .join("projects")
        .join(claude::slug(&dir.to_string_lossy()));
    fs::read_dir(project)
        .ok()?
        .flatten()
        .map(|f| f.path())
        .filter(|path| path.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|path| {
            let meta = path.metadata().ok()?;
            (meta.len() > 0).then(|| Some((meta.modified().ok()?, path)))?
        })
        .max()
        .map(|(_, path)| path)
}

/// Directories with a saved conversation, most recently used first.
pub fn recent() -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    let Ok(projects) = fs::read_dir(claude::claude_dir().join("projects")) else {
        return Vec::new();
    };
    for project in projects.flatten() {
        let Ok(files) = fs::read_dir(project.path()) else {
            continue;
        };
        let newest = files
            .flatten()
            .filter(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
            .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
            .max();
        let Some((modified, transcript)) = newest else {
            continue;
        };
        if let Some(cwd) = transcript_cwd(&transcript).filter(|c| c.is_dir()) {
            found.push((modified, cwd));
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut out: Vec<PathBuf> = Vec::new();
    for (_, dir) in found {
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// Expand a glob in which `*` stands for one whole path component.
fn expand_glob(pattern: &str) -> Vec<PathBuf> {
    let path = config::expand(pattern);
    let mut dirs = vec![PathBuf::from("/")];
    for part in path.components().skip(1) {
        let part = part.as_os_str();
        let mut next = Vec::new();
        for dir in dirs {
            if part == "*" {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                let mut children: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            && !p
                                .file_name()
                                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    })
                    .collect();
                children.sort();
                next.extend(children);
            } else if dir.join(part).is_dir() {
                next.push(dir.join(part));
            }
        }
        dirs = next;
    }
    dirs
}

/// Every known project directory: recent ones first, then the configured roots.
pub fn candidates(cfg: &Config) -> Vec<PathBuf> {
    let mut out = recent();
    for root in &cfg.project_roots {
        for dir in expand_glob(root) {
            if !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out
}

fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Turn what the user typed into a directory: a path, or the name of a known project
/// (exact, then ignoring case and punctuation, then as a substring).
pub fn resolve(cfg: &Config, name: &str) -> Result<PathBuf> {
    let path = config::expand(name);
    if path.is_dir() {
        return Ok(path.canonicalize().unwrap_or(path));
    }
    let all = candidates(cfg);
    let base = |p: &PathBuf| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let wanted = squash(name);
    type Tier<'a> = Box<dyn Fn(&PathBuf) -> bool + 'a>;
    let tiers: [Tier; 4] = [
        Box::new(|p| base(p) == name || p.ends_with(name)),
        Box::new(|p| squash(&base(p)) == wanted),
        Box::new(|p| squash(&base(p)).contains(&wanted)),
        Box::new(|p| squash(&p.to_string_lossy()).contains(&wanted)),
    ];
    for tier in tiers {
        let matches: Vec<&PathBuf> = all.iter().filter(|p| tier(p)).collect();
        match matches.as_slice() {
            [] => continue,
            [one] => return Ok((*one).clone()),
            many => {
                let list: Vec<String> = many.iter().map(|p| p.display().to_string()).collect();
                bail!("'{name}' matches several projects: {}", list.join(", "))
            }
        }
    }
    bail!("'{name}' is neither a directory nor a known project")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_expands_one_level_per_star() {
        let root = std::env::temp_dir().join(format!("ccm-glob-{}", std::process::id()));
        for dir in ["rust/alpha", "rust/beta", "cpp/gamma", "cpp/.hidden"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("rust/file"), "").unwrap();
        let found = expand_glob(&format!("{}/*/*", root.display()));
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["gamma", "alpha", "beta"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn squash_ignores_case_and_punctuation() {
        assert_eq!(squash("Claude-Code_Manager 2"), "claudecodemanager2");
    }

    #[test]
    fn cwd_is_read_from_a_transcript() {
        let file = std::env::temp_dir().join(format!("ccm-cwd-{}.jsonl", std::process::id()));
        fs::write(
            &file,
            "{\"type\":\"mode\"}\n{\"type\":\"user\",\"cwd\":\"/tmp/a \\\"b\\\"\",\"x\":1}\n",
        )
        .unwrap();
        assert_eq!(transcript_cwd(&file), Some(PathBuf::from("/tmp/a \"b\"")));
        fs::remove_file(file).unwrap();
    }
}
