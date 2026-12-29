# agent-wrapper

Launch coding agents from named profiles. A profile keeps one agent's command, arguments and environment variables under a short name.

It runs on Linux and macOS. Install the agents themselves separately.

## Install

```console
$ cargo install --locked --git https://github.com/sethyanow/agent-tools agent-wrapper
```

This needs Rust 1.85 or newer.

## Use

`agent-wrapper init` writes a commented example config, and `agent-wrapper path` prints where it is. A config looks like this:

```yaml
profiles:
  claude-fast:
    command: claude
    args: ["--model", "haiku"]
    env:
      MAX_THINKING_TOKENS: 4096

  claude-deep:
    extends: claude-fast
    args: ["--model", "opus"]
```

Launch a profile by its name. Everything after the name goes to the agent:

```console
$ agent-wrapper claude-fast --resume
```

Print what a profile would run, as a command you can paste into sh, bash or zsh:

```console
$ agent-wrapper show claude-fast
command -p env MAX_THINKING_TOKENS=4096 claude --model haiku
```

`agent-wrapper list` prints every profile with its parent. `agent-wrapper --help` has the other commands and flags.

agent-wrapper replaces itself with the agent, so the exit code is the agent's own. Before that point it exits with 2 for a usage or config problem, 126 for a command that cannot run and 127 for a command that is not found.

## Config

The example that `init` writes describes every field. These rules are easy to miss:

- The config is `$XDG_CONFIG_HOME/agent-wrapper/config.yaml`, or `~/.config/agent-wrapper/config.yaml`. `--config <PATH>` reads another file.
- `init` creates a config that only you can read, because `env` often holds keys.
- `init --force` keeps the permissions of a config that exists.
- `env` goes on top of your environment, and the profile wins.
- `clean: true` starts the agent with only your `PATH` and the profile's `env`.
- A `PATH` in `env` replaces yours, and the command is looked up on it.
- `--clean` and `--no-clean` override `clean` for one launch. Like every wrapper flag, they go before the profile name.
- `extends` names one parent, which cannot extend another profile.
- A child's `env` adds to its parent's. Its `args` replace the parent's list, and `append_args` adds to that list.
- A profile named after a built-in command, such as `list`, launches with `agent-wrapper run list`.

## Library

The crate is also a Rust library. It reads the same config and starts the same process, without the `agent-wrapper` command:

```toml
[dependencies]
agent-wrapper = { git = "https://github.com/sethyanow/agent-tools" }
```

```rust
use agent_wrapper::{Config, Env, config_path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let env: Env = std::env::vars_os().collect();
    let config = Config::load(&config_path(&env)?)?;
    let profile = config.profiles().get("claude-fast").ok_or("no such profile")?;

    let plan = profile.launch_plan(&["--resume".into()], &env);
    let status = plan.to_command().status()?;
    println!("{status}");
    Ok(())
}
```

`plan.env` is the whole environment of the process, with its secrets. `Debug` output of a `Profile` or a `LaunchPlan` leaves the values out, but `Debug` output of the `Command` prints them.
