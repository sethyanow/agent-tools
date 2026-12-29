# agent-tools

Rust tools for launching and working with coding agents. They share one Cargo workspace.

| Project | What it does |
| --- | --- |
| [agent-wrapper](projects/agent-wrapper) | Launches coding agents from named profiles. A command-line tool and a Rust library. |

## Work on this repo

Install [mise](https://mise.jdx.dev), then run these in a new clone:

```console
$ mise run setup
$ mise run check
```

`setup` installs the pre-commit hook. `check` runs the lint checks and the tests. [AGENTS.md](AGENTS.md) has the conventions.

## License

[MIT](LICENSE)
