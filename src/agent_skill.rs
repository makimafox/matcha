use std::{env, fs, path::PathBuf};

pub const SKILL_CONTENT: &str = include_str!("../.agents/skills/matcha-cli/SKILL.md");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harness {
    Codex,
    Claude,
    OpenCode,
    Pi,
}

impl Harness {
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::OpenCode => "OpenCode",
            Self::Pi => "Pi",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
        }
    }
}

#[derive(Clone, Debug)]
pub struct HarnessStatus {
    pub harness: Harness,
    pub skill_path: PathBuf,
    pub detected: bool,
    pub exists: bool,
    pub installed: bool,
}

pub fn detect() -> Vec<HarnessStatus> {
    [
        Harness::Codex,
        Harness::Claude,
        Harness::OpenCode,
        Harness::Pi,
    ]
    .into_iter()
    .filter_map(|harness| {
        let detected = find_cli(harness).is_some();
        let skill_path = skill_path(harness)?;
        let content = fs::read_to_string(&skill_path).ok();
        let exists = content.is_some();
        let installed = content.is_some_and(|content| content == SKILL_CONTENT);
        Some(HarnessStatus {
            harness,
            skill_path,
            detected,
            exists,
            installed,
        })
    })
    .collect()
}

fn find_cli(harness: Harness) -> Option<PathBuf> {
    let command = harness.command();
    let mut candidates: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| {
            env::split_paths(&path)
                .map(|directory| directory.join(command))
                .collect()
        })
        .unwrap_or_default();

    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        for directory in [
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".npm-global/bin",
            ".local/share/pnpm",
            ".opencode/bin",
        ] {
            candidates.push(home.join(directory).join(command));
        }
    }
    if harness == Harness::Codex {
        if let Some(codex_home) = env::var_os("CODEX_HOME").map(PathBuf::from) {
            candidates.push(codex_home.join("bin").join(command));
        }
    }
    candidates.extend([
        PathBuf::from("/opt/homebrew/bin").join(command),
        PathBuf::from("/usr/local/bin").join(command),
        PathBuf::from("/usr/bin").join(command),
    ]);
    candidates.into_iter().find(|candidate| candidate.is_file())
}

fn skill_path(harness: Harness) -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from)?;
    let skills_dir = match harness {
        Harness::Codex => env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"))
            .join("skills"),
        Harness::Claude => home.join(".claude/skills"),
        Harness::OpenCode => env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("opencode/skills"),
        Harness::Pi => home.join(".pi/agent/skills"),
    };
    Some(skills_dir.join("matcha-cli/SKILL.md"))
}

pub fn install(harness: Harness) -> Result<PathBuf, String> {
    let path =
        skill_path(harness).ok_or_else(|| "Could not find the user home directory".to_string())?;
    let directory = path
        .parent()
        .ok_or_else(|| "Could not find the skill directory".to_string())?;
    fs::create_dir_all(directory)
        .map_err(|error| format!("Could not create {}: {error}", directory.display()))?;

    let temporary = directory.join("SKILL.md.matcha-tmp");
    fs::write(&temporary, SKILL_CONTENT)
        .map_err(|error| format!("Could not write global skill: {error}"))?;
    fs::rename(&temporary, &path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!(
            "Could not install global skill at {}: {error}",
            path.display()
        )
    })?;
    Ok(path)
}
