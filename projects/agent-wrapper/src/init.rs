pub fn template() -> &'static str {
    r#"# agent-wrapper config
#
# Each profile is one way to launch an agent:  agent-wrapper <name>
# See what a profile would run:                agent-wrapper show <name>
#
# Fields
#   command:      binary to launch, a bare name (PATH lookup) or absolute path
#   args:         argument list, default []
#   env:          environment variables overlaid on yours, default {}
#   clean:        true launches with only PATH and the resolved env, default false
#   agent_type:   free-form label, used by `list --type`
#   extends:      name of a parent profile to inherit from
#   append_args:  arguments added after the parent's args
#
# Inheritance
#   command, clean, agent_type   child value, else the parent's
#   env                          parent's map, child names overwrite
#   args                         child list replaces the parent's whole list
#   append_args                  parent list plus child list
#                                needs extends, cannot be combined with args
#   A parent cannot itself extend another profile.
#
# Rules
#   Names use letters, digits, dash, underscore. No leading dash.
#   Unknown keys are errors, so typos fail loudly.
#   env values must be scalars. Numbers and booleans become text.

profiles:

  # Plain launch, nothing routed.
  claude:
    command: claude
    args: ["--model", "opus"]

  # Claude Code through a local cliproxyapi. Values are the defaults from
  # https://help.router-for.me/agent-client/claude-code.html
  # The env does the routing, so children only pick models and effort.
  proxy:
    command: claude
    env:
      ANTHROPIC_AUTH_TOKEN: <your_api_key>
      ANTHROPIC_BASE_URL: http://127.0.0.1:8317
      CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY: 1
      API_TIMEOUT_MS: 600000
      BASH_DEFAULT_TIMEOUT_MS: 600000
      BASH_MAX_TIMEOUT_MS: 600000
      CLAUDE_API_TIMEOUT: 600000
      CLAUDE_CODE_MAX_CONTEXT_TOKENS: 200000
      CLAUDE_AUTOCOMPACT_PCT_OVERRIDE: 95
      DISABLE_TELEMETRY: 1
      MCP_TIMEOUT: 30000
      MCP_TOOL_TIMEOUT: 600000
    clean: false
    agent_type: claude

  # The opus/sonnet/haiku aliases map to whatever the proxy serves,
  # so one profile per upstream model is enough.
  glm:
    extends: proxy
    args: ["--model", "opus", "--effort", "high"]
    env:
      ANTHROPIC_DEFAULT_OPUS_MODEL: GLM-5.3
      ANTHROPIC_DEFAULT_SONNET_MODEL: GLM-5.3-Flash
      ANTHROPIC_DEFAULT_HAIKU_MODEL: GLM-5.3-Flash
      CLAUDE_CODE_MAX_CONTEXT_TOKENS: 1000000
      CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT: 1

  # Codex through the same proxy. Codex takes config as `-c key=value`,
  # so children append to the parent's list. env_key names the env var
  # Codex reads the key from: export CLIPROXY_API_KEY yourself, and the
  # key never touches this file or argv.
  codex-proxy:
    command: codex
    args: [
      "-c", 'model_provider="cliproxyapi"',
      "-c", 'model_providers.cliproxyapi.name="OpenAI"',
      "-c", 'model_providers.cliproxyapi.base_url="http://127.0.0.1:8317/v1"',
      "-c", 'model_providers.cliproxyapi.wire_api="responses"',
      "-c", 'model_providers.cliproxyapi.env_key="CLIPROXY_API_KEY"',
    ]
    agent_type: codex

  codex-fast:
    extends: codex-proxy
    append_args: ["-c", 'model="gpt-5.6-luna"', "-c", 'model_reasoning_effort="low"']
"#
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_wrapper::Config;

    const FIELDS: [&str; 7] = [
        "command:",
        "args:",
        "append_args:",
        "env:",
        "clean:",
        "agent_type:",
        "extends:",
    ];

    fn profile_block() -> &'static str {
        template()
            .split_once("\nprofiles:\n")
            .expect("template must carry a profiles block")
            .1
    }

    fn field_notes() -> &'static str {
        template()
            .split_once("\nprofiles:\n")
            .expect("template must carry a profiles block")
            .0
    }

    fn declaration_count(key: &str) -> usize {
        profile_block()
            .lines()
            .filter(|line| line.trim_start().starts_with(key))
            .count()
    }

    #[test]
    fn template_parses_as_a_valid_config() {
        let config = template()
            .parse::<Config>()
            .expect("template must parse with our own parser");
        assert!(
            !config.profiles().is_empty(),
            "template should define at least one example profile"
        );
    }

    #[test]
    fn template_demonstrates_the_full_profile_schema() {
        let config = template().parse::<Config>().unwrap();
        let full = config
            .profiles()
            .values()
            .find(|p| !p.args.is_empty() && !p.env.is_empty() && p.agent_type.is_some());
        assert!(
            full.is_some(),
            "some profile should set args, env, and agent_type"
        );
    }

    #[test]
    fn template_profiles_show_every_field() {
        for key in FIELDS {
            assert!(
                profile_block().contains(key),
                "the example profiles should show the '{key}' field"
            );
        }
    }

    #[test]
    fn template_notes_carry_an_entry_for_every_field() {
        for key in FIELDS {
            let listed = field_notes()
                .lines()
                .any(|line| line.trim_start_matches(['#', ' ']).starts_with(key));
            assert!(listed, "the field notes should open an entry with '{key}'");
        }
    }

    #[test]
    fn template_profiles_declare_exactly_one_of_command_or_extends() {
        let config = template().parse::<Config>().unwrap();
        assert_eq!(
            declaration_count("command:") + declaration_count("extends:"),
            config.profiles().len(),
            "each profile should declare exactly one of command or extends"
        );
    }

    #[test]
    fn template_child_profiles_take_their_command_from_their_parent() {
        let config = template().parse::<Config>().unwrap();
        for (child_name, parent_name) in [("glm", "proxy"), ("codex-fast", "codex-proxy")] {
            let parent = &config.profiles()[parent_name];
            let child = &config.profiles()[child_name];
            assert_eq!(
                (child.extends.as_deref(), child.command.as_str()),
                (Some(parent_name), parent.command.as_str()),
                "{child_name} should extend {parent_name} and inherit its command"
            );
        }
    }

    #[test]
    fn template_shows_both_arg_merge_modes() {
        let config = template().parse::<Config>().unwrap();
        let replaced = &config.profiles()["glm"];
        let appended = &config.profiles()["codex-fast"];
        assert_eq!(
            replaced.args,
            ["--model", "opus", "--effort", "high"],
            "glm should replace the parent's args"
        );
        assert!(
            appended
                .args
                .starts_with(&config.profiles()["codex-proxy"].args),
            "codex-fast should keep the parent's args in front of its own"
        );
        assert!(
            appended.args.len() > config.profiles()["codex-proxy"].args.len(),
            "codex-fast should add args after the parent's"
        );
    }

    #[test]
    fn template_is_annotated() {
        let text = template();
        let comment_lines = text.lines().filter(|l| l.trim_start().starts_with('#'));
        assert!(
            comment_lines.count() >= 5,
            "template should carry real annotations, got:\n{text}"
        );
    }

    #[test]
    fn template_ends_with_a_newline() {
        assert!(template().ends_with('\n'));
    }
}
