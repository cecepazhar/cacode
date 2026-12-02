//! `cacode setup` — first-run wizard. Keys go straight to the encrypted vault via `CaCodeConfig::save`.

use crate::config::{CaCodeConfig, CustomProviderConfig};
use anyhow::{anyhow, Result};
use std::io::{BufRead, Write};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Anthropic { api_key: String },
    OpenAi { api_key: String },
    Ollama { url: String, model: String },
    Compatible { name: String, base_url: String, api_key: String, model: String },
}

/// True when nothing is configured: no provider key in config/env and no custom provider.
pub fn needs_setup(cfg: &CaCodeConfig) -> bool {
    let set = |v: &Option<String>, env: &str| v.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) || std::env::var(env).map(|s| !s.trim().is_empty()).unwrap_or(false);
    !(set(&cfg.openai_api_key, "OPENAI_API_KEY")
        || set(&cfg.anthropic_api_key, "ANTHROPIC_API_KEY")
        || set(&cfg.router9_api_key, "ROUTER9_API_KEY")
        || set(&cfg.antigravity_zen_api_key, "ANTIGRAVITY_API_KEY")
        || set(&cfg.ollama_url, "OLLAMA_URL")
        || !cfg.custom_providers.is_empty())
}

/// Apply a wizard choice to the config (pure; the caller saves).
pub fn apply(cfg: &mut CaCodeConfig, choice: Choice) -> Result<()> {
    match choice {
        Choice::Anthropic { api_key } => {
            if api_key.trim().is_empty() {
                return Err(anyhow!("API key is empty"));
            }
            cfg.anthropic_api_key = Some(api_key.trim().to_string());
        }
        Choice::OpenAi { api_key } => {
            if api_key.trim().is_empty() {
                return Err(anyhow!("API key is empty"));
            }
            cfg.openai_api_key = Some(api_key.trim().to_string());
        }
        Choice::Ollama { url, model } => {
            cfg.ollama_url = Some(if url.trim().is_empty() { "http://localhost:11434".into() } else { url.trim().into() });
            cfg.ollama_model = Some(if model.trim().is_empty() { "llama3".into() } else { model.trim().into() });
        }
        Choice::Compatible { name, base_url, api_key, model } => {
            if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
                return Err(anyhow!("base URL must start with http:// or https://"));
            }
            let name = name.trim().to_string();
            if name.is_empty() || model.trim().is_empty() {
                return Err(anyhow!("name and model are required"));
            }
            let id = name.to_lowercase().replace(' ', "-");
            cfg.custom_providers.retain(|c| c.id != id);
            cfg.custom_providers.push(CustomProviderConfig { id: id.clone(), name, base_url: base_url.trim().into(), api_key: api_key.trim().into(), model: model.trim().into() });
            cfg.fallback_1 = Some(id);
        }
    }
    Ok(())
}

fn ask(input: &mut dyn BufRead, out: &mut dyn Write, prompt: &str) -> Result<String> {
    write!(out, "{prompt}")?;
    out.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Run the interactive wizard against arbitrary streams (testable).
pub fn wizard(cfg: &mut CaCodeConfig, input: &mut dyn BufRead, out: &mut dyn Write) -> Result<Choice> {
    writeln!(out, "CACode setup — pick a provider. Keys are stored encrypted in ~/.cacode (never sent anywhere).\n")?;
    writeln!(out, "  1) Anthropic (Claude)\n  2) OpenAI\n  3) Ollama (local, no key)\n  4) Other OpenAI-compatible (OpenRouter, Groq, DeepSeek, vLLM, OmniRoute, 9Router…)\n")?;
    let choice = loop {
        match ask(input, out, "Choice [1-4]: ")?.as_str() {
            "1" => break Choice::Anthropic { api_key: ask(input, out, "Anthropic API key (input is visible): ")? },
            "2" => break Choice::OpenAi { api_key: ask(input, out, "OpenAI API key (input is visible): ")? },
            "3" => {
                let url = ask(input, out, "Ollama URL [http://localhost:11434]: ")?;
                let model = ask(input, out, "Model [llama3]: ")?;
                break Choice::Ollama { url, model };
            }
            "4" => {
                let name = ask(input, out, "Name (e.g. openrouter): ")?;
                let base_url = ask(input, out, "Base URL (e.g. https://openrouter.ai/api/v1): ")?;
                let api_key = ask(input, out, "API key (blank if none): ")?;
                let model = ask(input, out, "Model id: ")?;
                break Choice::Compatible { name, base_url, api_key, model };
            }
            "" => return Err(anyhow!("setup cancelled")),
            _ => writeln!(out, "Enter 1, 2, 3 or 4.")?,
        }
    };
    apply(cfg, choice.clone())?;
    Ok(choice)
}

/// `cacode setup`: interactive, saves config.
pub fn run() -> Result<()> {
    let mut cfg = CaCodeConfig::load().unwrap_or_default();
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout();
    wizard(&mut cfg, &mut input, &mut out)?;
    cfg.save()?;
    writeln!(out, "\nSaved. Run `cacode doctor` to verify, then `cacode` to start.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn anthropic_key_is_applied() {
        let mut cfg = CaCodeConfig::default();
        apply(&mut cfg, Choice::Anthropic { api_key: " sk-ant-1 ".into() }).unwrap();
        assert_eq!(cfg.anthropic_api_key.as_deref(), Some("sk-ant-1"));
        assert!(apply(&mut cfg, Choice::OpenAi { api_key: "  ".into() }).is_err());
    }

    #[test]
    fn compatible_provider_validates_and_becomes_fallback_1() {
        let mut cfg = CaCodeConfig::default();
        assert!(apply(&mut cfg, Choice::Compatible { name: "x".into(), base_url: "ftp://bad".into(), api_key: "".into(), model: "m".into() }).is_err());
        apply(&mut cfg, Choice::Compatible { name: "Open Router".into(), base_url: "https://openrouter.ai/api/v1".into(), api_key: "k".into(), model: "m".into() }).unwrap();
        assert_eq!(cfg.custom_providers[0].id, "open-router");
        assert_eq!(cfg.fallback_1.as_deref(), Some("open-router"));
    }

    #[test]
    fn wizard_reads_choices_and_retries_invalid() {
        let mut cfg = CaCodeConfig::default();
        let mut input = Cursor::new(b"9\n3\n\nqwen\n".to_vec());
        let mut out = Vec::new();
        let c = wizard(&mut cfg, &mut input, &mut out).unwrap();
        assert_eq!(c, Choice::Ollama { url: "".into(), model: "qwen".into() });
        assert_eq!(cfg.ollama_url.as_deref(), Some("http://localhost:11434"));
        assert_eq!(cfg.ollama_model.as_deref(), Some("qwen"));
        assert!(String::from_utf8(out).unwrap().contains("Enter 1, 2, 3 or 4."));
    }

    #[test]
    fn empty_choice_cancels() {
        let mut cfg = CaCodeConfig::default();
        assert!(wizard(&mut cfg, &mut Cursor::new(b"\n".to_vec()), &mut Vec::new()).is_err());
    }
}
