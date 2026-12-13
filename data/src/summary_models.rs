//! The summary picker reads cached model metadata or a provider's list command.
//! No prompts, meeting data, user-supplied programs or CLI arguments are involved.
use crate::shapes::{SummaryModelView as Model, SummaryProviderView as Provider};

const BUILTINS: [&str; 4] = ["claude", "codex", "gemini", "ollama"];

fn model(id: &str, label: &str) -> Model {
    Model {
        id: id.into(),
        label: label.into(),
    }
}

fn claude_aliases() -> Vec<Model> {
    // Claude Code accepts these aliases via --model, but has no list command.
    vec![
        model("sonnet", "Claude Sonnet"),
        model("opus", "Claude Opus"),
        model("fable", "Claude Fable"),
    ]
}

fn simulated() -> bool {
    cfg!(any(test, target_arch = "wasm32")) || std::env::var_os("EXACT_AGENT").is_some()
}

pub(crate) fn initial_providers() -> Vec<Provider> {
    let fixture = simulated();
    BUILTINS
        .into_iter()
        .map(|id| {
            let models = match id {
                "claude" => claude_aliases(),
                "codex" if fixture => vec![model("gpt-5.4", "GPT-5.4")],
                "gemini" if fixture => vec![model("auto", "Auto")],
                "ollama" if fixture => vec![model("llama3.2:latest", "llama3.2:latest")],
                _ => vec![],
            };
            Provider {
                id: id.into(),
                installed: fixture,
                loading: false,
                detail: if fixture {
                    count(&models)
                } else {
                    String::new()
                },
                models,
            }
        })
        .collect()
}

fn count(models: &[Model]) -> String {
    if models.len() == 1 {
        "1 model".into()
    } else {
        format!("{} models", models.len())
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::agents_cli::{cli_environment, run_subprocess, safe_temp_dir};
    use crate::{EarshotData, EarshotStore};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    impl EarshotData {
        pub(crate) fn refresh_summary_models(&self, store: &mut EarshotStore, requested: &str) {
            if simulated() {
                return;
            }
            // One in-flight job per built-in, so an offline provider can't block another.
            for provider in &mut store.summary_providers {
                if provider.loading || (!requested.is_empty() && provider.id != requested) {
                    continue;
                }
                let id = provider.id.clone();
                let shared = Arc::clone(&self.store);
                let changed = Arc::clone(&self.changed);
                provider.loading = true;
                provider.detail = "Checking models…".into();
                let result = std::thread::Builder::new()
                    .name(format!("earshot-models-{id}"))
                    .spawn(move || {
                        let discovered = discover(&id);
                        if let Ok(mut guard) = shared.lock() {
                            if let Some(row) = guard
                                .as_mut()
                                .and_then(|s| s.summary_providers.iter_mut().find(|p| p.id == id))
                            {
                                *row = discovered;
                            }
                        }
                        Self::notify_changed(&changed);
                    });
                if result.is_err() {
                    provider.loading = false;
                    provider.detail = "Could not refresh models.".into();
                }
            }
        }
    }

    fn discover(id: &str) -> Provider {
        let mut row = Provider {
            id: id.into(),
            ..Default::default()
        };
        if !BUILTINS.contains(&id) {
            return row;
        }
        let Some(path) = crate::summary_cli::resolve(id) else {
            row.detail = "CLI not found.".into();
            return row;
        };
        row.installed = true;
        let missing = match id {
            "claude" => {
                row.models = claude_aliases();
                "No model aliases."
            }
            "codex" => {
                if let Some(cache) = codex_cache().and_then(|p| std::fs::read(p).ok()) {
                    row.models = json_models(&cache, "codex");
                }
                "Run Codex once, then refresh."
            }
            "gemini" => {
                if let Some(output) = list(&path, &["models", "list", "--output-format", "json"]) {
                    row.models = json_models(&output, "gemini");
                }
                if row.models.is_empty() {
                    row.models = vec![model("auto", "Auto")];
                    row.detail = "Sign in to Gemini and refresh for more models.".into();
                    return row;
                }
                "No models found."
            }
            "ollama" => {
                let Some(output) = list(&path, &["list"]) else {
                    row.detail = "Open Ollama and refresh.".into();
                    return row;
                };
                row.models = ollama_models(&output);
                "Install an Ollama model, then refresh."
            }
            _ => unreachable!(),
        };
        row.detail = if row.models.is_empty() {
            missing.into()
        } else {
            count(&row.models)
        };
        row
    }

    fn list(path: &Path, args: &[&str]) -> Option<Vec<u8>> {
        let cwd = safe_temp_dir();
        let output = run_subprocess(
            path,
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            Some(&cli_environment(path, &cwd)),
            Some(&cwd),
            &[],
            8,
        )
        .ok()?;
        (output.status == 0).then_some(output.stdout)
    }

    fn codex_cache() -> Option<PathBuf> {
        let base = std::env::var_os("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".codex")))?;
        Some(base.join("models_cache.json"))
    }

    fn json_models(data: &[u8], provider: &str) -> Vec<Model> {
        let Ok(root) = serde_json::from_slice::<serde_json::Value>(data) else {
            return vec![];
        };
        let items = root.get("models").unwrap_or(&root);
        let mut models = vec![];
        for entry in items.as_array().into_iter().flatten() {
            let (slug, display) = if provider == "codex" {
                if entry.get("visibility").is_some_and(|v| v != "list") {
                    continue;
                }
                (&entry["slug"], &entry["display_name"])
            } else {
                (
                    entry.get("modelId").unwrap_or(&entry["id"]),
                    &entry["displayName"],
                )
            };
            if let Some(id) = slug.as_str() {
                push_model(&mut models, id, display.as_str().unwrap_or(id));
            }
        }
        models
    }

    fn push_model(models: &mut Vec<Model>, id: &str, label: &str) {
        if id.is_empty()
            || id.starts_with('-')
            || id.chars().any(char::is_whitespace)
            || models.iter().any(|m| m.id == id)
        {
            return;
        }
        models.push(model(id, if label.is_empty() { id } else { label }));
    }

    fn ollama_models(data: &[u8]) -> Vec<Model> {
        let mut models = vec![];
        for line in String::from_utf8_lossy(data).lines() {
            let mut fields = line.split_whitespace();
            if let (Some(id), Some(hash)) = (fields.next(), fields.next()) {
                if hash == "ID" {
                    continue;
                }
                push_model(&mut models, id, id);
            }
        }
        models
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn preserves_display_labels_and_skips_hidden_and_duplicate_models() {
            let cache =
                br#"{"models":[{"slug":"test-1","display_name":"Test 1","visibility":"list"},
                {"slug":"old","visibility":"hide"},{"slug":"test-1"},{"slug":"--bad"}]}"#;
            assert_eq!(json_models(cache, "codex"), [model("test-1", "Test 1")]);
            let gemini = br#"[{"modelId":"auto","displayName":"Auto"},{"id":"gemini-3.5-flash"}]"#;
            assert_eq!(
                json_models(gemini, "gemini"),
                [
                    model("auto", "Auto"),
                    model("gemini-3.5-flash", "gemini-3.5-flash")
                ]
            );
            assert!(json_models(b"invalid", "gemini").is_empty());
        }

        #[test]
        fn ollama_list_preserves_full_names_and_tags() {
            let data = b"NAME ID SIZE MODIFIED\nowner/name:tag 789ab 3 GB 1 week ago\n\nfoo:latest 1234 1 GB 2 days ago\n";
            assert_eq!(
                ollama_models(data),
                [
                    model("owner/name:tag", "owner/name:tag"),
                    model("foo:latest", "foo:latest")
                ]
            );
        }

        #[test]
        fn refresh_cannot_probe_a_custom_command_or_mutate_saved_settings() {
            let mut store = EarshotStore::new_in_memory();
            let saved = store.settings.summary_model.clone();
            assert!(
                !store
                    .dispatch_action("refresh_summary_models", "/tmp/my-cli", "", "", 0.0)
                    .ok
            );
            assert!(
                store
                    .dispatch_action("refresh_summary_models", "ollama", "", "", 0.0)
                    .ok
            );
            assert_eq!(store.settings.summary_model, saved);
            assert_eq!(store.summary_providers[3].models[0].id, "llama3.2:latest");
        }
    }
}
