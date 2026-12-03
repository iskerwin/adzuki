//! Starts `adzuki lsp` for Beancount files. Zed's settings give the root ledger:
//! `"lsp": {"adzuki": {"initialization_options": {"ledger": "/path/main.beancount"}}}`; without it, the first file
//! opened is the root.

use zed_extension_api::{self as zed, LanguageServerId, Result, serde_json, settings::LspSettings};

struct Adzuki;

impl zed::Extension for Adzuki {
    fn new() -> Self {
        Adzuki
    }

    fn language_server_command(
        &mut self,
        _id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let settings = LspSettings::for_worktree("adzuki", worktree).ok();
        let command = settings
            .as_ref()
            .and_then(|s| s.binary.as_ref())
            .and_then(|b| b.path.clone())
            .or_else(|| worktree.which("adzuki"))
            .ok_or("adzuki isn't on PATH; install it or set lsp.adzuki.binary.path")?;
        Ok(zed::Command {
            command,
            args: vec!["lsp".into()],
            env: Vec::new(),
        })
    }

    fn language_server_initialization_options(
        &mut self,
        _id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<Option<serde_json::Value>> {
        Ok(LspSettings::for_worktree("adzuki", worktree)
            .ok()
            .and_then(|s| s.initialization_options))
    }
}

zed::register_extension!(Adzuki);
