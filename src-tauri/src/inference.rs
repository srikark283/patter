use crate::db::Settings;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CleanupProvider {
    #[default]
    Ollama,
    #[serde(alias = "patter")]
    BuiltIn,
    Compatible,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BuiltInModel {
    #[default]
    #[serde(rename = "patter-1-nano", alias = "patter_flash")]
    Patter1Nano,
    #[serde(rename = "patter-1-mini")]
    Patter1Mini,
    #[serde(rename = "patter-1-omni")]
    Patter1Omni,
}

pub fn cleanup(
    db: &crate::db::Db,
    settings: &Settings,
    text: &str,
    extra: Option<&str>,
    app_name: Option<&str>,
    mut on_partial: impl FnMut(&str),
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
    let cleaned = match settings.cleanup_provider {
        CleanupProvider::Ollama => crate::ollama::cleanup(
            settings
                .ollama_model
                .as_deref()
                .ok_or("Select an Ollama cleanup model")?,
            text,
            extra,
            settings.ollama_keep_alive_minutes,
            on_partial,
            cancelled,
        ),
        CleanupProvider::Compatible => {
            if cancelled() { return Err(crate::ollama::CLEANUP_CANCELLED.into()); }
            let connection = db.get_connection(crate::compatible_llm::Endpoint::Chat)?.ok_or("Configure the custom LLM in Intelligence")?;
            let result = connection.complete(&crate::ollama::cleanup_messages(text, extra));
            if cancelled() { return Err(crate::ollama::CLEANUP_CANCELLED.into()); }
            let cleaned = result?.replace("[EMPTY]", "").trim().to_string();
            if cleaned.is_empty() { return Err("The LLM returned no cleaned text".into()); }
            on_partial(&cleaned);
            Ok(cleaned)
        }
        CleanupProvider::BuiltIn => {
            crate::built_in::cleanup(settings, text, extra, app_name, on_partial, cancelled)
        }
    };
    finalize_cleanup(settings, cleaned)
}

fn finalize_cleanup(settings: &Settings, result: Result<String, String>) -> Result<String, String> {
    // Cleanup may change a dictionary term's spelling or capitalization again.
    result.map(|cleaned| {
        crate::dictionary::apply(
            &cleaned,
            &settings.custom_prompt,
            &settings.dictionary_aliases,
        )
    })
}

impl BuiltInModel {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Patter1Nano => "patter-1-nano",
            Self::Patter1Mini => "patter-1-mini",
            Self::Patter1Omni => "patter-1-omni",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Patter1Nano => "patter-1-nano",
            Self::Patter1Mini => "patter-1-mini",
            Self::Patter1Omni => "patter-1-omni",
        }
    }
}

/// Retire experimental models without discarding other preferences or silently
/// activating a different model with different capabilities.
pub fn load_settings(content: &str) -> Result<Settings, serde_json::Error> {
    let mut value: serde_json::Value = serde_json::from_str(content)?;
    let retired = matches!(
        value["built_in_model"].as_str(),
        Some("s1_mini" | "qwen3_4b" | "qwen3_1_7b")
    );
    let legacy_provider = value["cleanup_provider"] == "s1_mini";
    let missing_model = value.get("built_in_model").is_none();
    if legacy_provider { value["cleanup_provider"] = "built_in".into(); }
    if retired { value["built_in_model"] = "patter-1-nano".into(); }
    let mut settings: Settings = serde_json::from_value(value)?;
    if (retired || legacy_provider || missing_model) && settings.cleanup_provider == CleanupProvider::BuiltIn {
        settings.llm_cleanup_enabled = false;
    }
    Ok(settings)
}
pub fn app_profile<'a>(settings: &'a Settings, app: &str) -> Option<&'a crate::db::AppProfile> {
    let app = app.to_lowercase();
    settings.app_profiles.iter().find(|p| {
        p.app
            .to_lowercase()
            .split(',')
            .map(str::trim)
            .any(|name| !name.is_empty() && app.contains(name))
    })
}

// Preserve older facts without embeddings when using Ollama cleanup.
pub fn local_memory_context<'a>(
    memories: impl Iterator<Item = &'a crate::db::MemoryFact>,
    transcript: &str,
) -> String {
    fn words(text: &str) -> std::collections::HashSet<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| {
                w.len() >= 3
                    && ![
                        "the", "and", "for", "that", "this", "with", "from", "have", "please",
                        "about",
                    ]
                    .contains(w)
            })
            .map(str::to_owned)
            .collect()
    }
    let query = words(transcript);
    let mut memories: Vec<_> = memories
        .enumerate()
        .filter_map(|(index, fact)| {
            let score = words(&fact.content).intersection(&query).count();
            (score > 0).then_some((score, index, &fact.content))
        })
        .collect();
    memories.sort_by_key(|(score, index, _)| (std::cmp::Reverse(*score), *index));
    let facts: Vec<_> = memories
        .into_iter()
        .take(3)
        .map(|(_, _, fact)| format!("- {}", fact.chars().take(1200).collect::<String>()))
        .collect();
    if facts.is_empty() {
        String::new()
    } else {
        format!("Relevant facts from user's memory:\n{}", facts.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_results_restore_dictionary_spellings() {
        let settings = Settings {
            cleanup_provider: CleanupProvider::BuiltIn,
            custom_prompt: "OpenAI, Kubernetes, Anthropic, Srikar".into(),
            dictionary_aliases: std::collections::BTreeMap::from([(
                "OpenAI".into(),
                vec!["o pen aye eye".into()],
            )]),
            ..Settings::default()
        };
        // Supply model output directly: finalization must not depend on app routing or installed weights.
        for (text, expected) in [
            ("Ask Open AI, then antropic.", "Ask OpenAI, then Anthropic."),
            ("Ask o pen aye eye.", "Ask OpenAI."),
            ("(cubernetes) is up.", "(Kubernetes) is up."),
            ("OpenAI is down.", "OpenAI is down."),
            (
                "Open the door; post the results.",
                "Open the door; post the results.",
            ),
            ("a sri lankan recipe", "a sri lankan recipe"),
            ("", ""),
        ] {
            assert_eq!(
                finalize_cleanup(&settings, Ok(text.to_owned())).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn cleanup_failures_are_preserved_without_dictionary_rewriting() {
        let settings = Settings {
            custom_prompt: "OpenAI".into(),
            ..Settings::default()
        };
        for error in ["Open AI model unavailable", crate::ollama::CLEANUP_CANCELLED] {
            assert_eq!(
                finalize_cleanup(&settings, Err(error.into())),
                Err(error.into())
            );
        }
    }

    #[test]
    fn cleanup_configuration_errors_still_propagate() {
        let settings = Settings {
            cleanup_provider: CleanupProvider::Ollama,
            ollama_model: None,
            custom_prompt: "OpenAI".into(),
            ..Settings::default()
        };
        let db = crate::db::Db::with_data_dir(std::env::temp_dir());
        assert_eq!(
            cleanup(&db, &settings, "Open AI", None, None, |_| {}, || false),
            Err("Select an Ollama cleanup model".into())
        );
    }

    #[test]
    fn saved_providers_migrate_without_changing_ollama_selection() {
        for (saved, expected) in [
            ("ollama", CleanupProvider::Ollama),
            ("s1_mini", CleanupProvider::BuiltIn),
            ("patter", CleanupProvider::BuiltIn),
            ("built_in", CleanupProvider::BuiltIn),
        ] {
            let mut value = serde_json::to_value(Settings::default()).unwrap();
            value["cleanup_provider"] = saved.into();
            value["llm_cleanup_enabled"] = true.into();
            value["ollama_model"] = "my-local-model".into();
            value.as_object_mut().unwrap().remove("built_in_model");
            // Old manual controls are ignored rather than silently remaining active.
            value["s1_options"] =
                serde_json::json!({"styling":"casual","structure":"lists","context":"email"});
            let settings = load_settings(&value.to_string()).unwrap();
            assert_eq!(settings.cleanup_provider, expected);
            assert_eq!(settings.llm_cleanup_enabled, expected == CleanupProvider::Ollama);
            assert_eq!(settings.built_in_model, BuiltInModel::Patter1Nano);
            assert_eq!(settings.ollama_model.as_deref(), Some("my-local-model"));
            assert!(serde_json::to_value(settings)
                .unwrap()
                .get("s1_options")
                .is_none());
        }
        assert_eq!(
            serde_json::to_value(CleanupProvider::BuiltIn).unwrap(),
            "built_in"
        );
        assert_eq!(
            serde_json::to_value(BuiltInModel::Patter1Nano).unwrap(),
            "patter-1-nano"
        );
    }

    #[test]
    fn retired_models_require_setup_and_preserve_unrelated_preferences() {
        for retired in ["s1_mini", "qwen3_4b", "qwen3_1_7b"] {
            let mut value = serde_json::to_value(Settings::default()).unwrap();
            value["cleanup_provider"] = "built_in".into();
            value["built_in_model"] = retired.into();
            value["llm_cleanup_enabled"] = true.into();
            value["ollama_model"] = "keep-my-model".into();
            value["language"] = "fr".into();
            let settings = load_settings(&value.to_string()).unwrap();
            assert_eq!(settings.built_in_model, BuiltInModel::Patter1Nano);
            assert!(!settings.llm_cleanup_enabled);
            assert_eq!(settings.ollama_model.as_deref(), Some("keep-my-model"));
            assert_eq!(settings.language, "fr");
            value["cleanup_provider"] = "ollama".into();
            assert!(
                load_settings(&value.to_string())
                    .unwrap()
                    .llm_cleanup_enabled
            );
        }
    }
    #[test]
    fn local_memory_lookup_works_without_embeddings_and_excludes_unrelated_facts() {
        let mut settings = Settings::default();
        settings.memories = [
            "Orbit deploys on Thursdays.",
            "I like green tea.",
            "Orbit's owner is Maya.",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, content)| crate::db::MemoryFact {
            id: i.to_string(),
            content: content.into(),
            embedding: vec![],
        })
        .collect();
        let context = local_memory_context(settings.memories.iter(), "send an Orbit update");
        assert!(context.contains("Thursdays") && context.contains("Maya"));
        assert!(!context.contains("tea"));
        assert!(local_memory_context(settings.memories.iter(), "hello there").is_empty());
    }
    #[test]
    fn old_settings_still_select_ollama() {
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        value.as_object_mut().unwrap().remove("cleanup_provider");
        let settings = load_settings(&value.to_string()).unwrap();
        assert_eq!(settings.cleanup_provider, CleanupProvider::Ollama);
    }

    #[test]
    fn dictionary_aliases_survive_settings_round_trips_and_default_for_old_files() {
        let mut settings = Settings::default();
        settings.custom_prompt = "Srikar".into();
        settings
            .dictionary_aliases
            .insert("Srikar".into(), vec!["shree car".into()]);
        let mut value = serde_json::to_value(&settings).unwrap();
        let restored = load_settings(&value.to_string()).unwrap();
        assert_eq!(restored.dictionary_aliases, settings.dictionary_aliases);
        assert_eq!(
            crate::dictionary::apply(
                "ask shree car",
                &restored.custom_prompt,
                &restored.dictionary_aliases
            ),
            "ask Srikar"
        );

        value.as_object_mut().unwrap().remove("dictionary_aliases");
        let legacy = load_settings(&value.to_string()).unwrap();
        assert!(legacy.dictionary_aliases.is_empty());
        assert_eq!(legacy.custom_prompt, "Srikar");
    }
}
