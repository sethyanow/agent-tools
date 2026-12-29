# agent-tools

A Cargo workspace for command-line tools that launch coding agents. Each tool lives in its own folder under `projects/`, with its own README. The first is `projects/agent-wrapper`.

Read [REVIEWING.md](REVIEWING.md) before you review.

## Commands

- `mise run setup` installs the pinned tools and the pre-commit hook. Run it once in a new clone.
- `mise run format` applies rustfmt.
- `mise run test` runs the tests.
- `mise run check` runs every lint check and the tests. Run it before you finish a change.

## agent-wrapper

The crate is a library and a CLI. The CLI loads configs and plans launches only through the library's public API, so both give the same answer.

## Scope and design

- Change only what the task needs. Fix lint and test failures you find, in their own commit.
- A fault you find on the way that is not the task: finish the task and report what you saw. Build nothing from it. If it blocks the task, fix it inside the task.
- Look for code that already does the job and extend it. A second way to do the same thing is a defect.
- Add no option, layer, retry, poll or fallback without a caller that uses it now. A test is not a caller.
- If a library or the system causes the fault, say so and stop. The owner decides whether we work around it.
- If a name needs a comment, change the name.
- One owner for each piece of state. A read changes nothing. UI code shows state and holds no rules.
- Values that may change go in config. Tool versions live only in `mise.toml`.
- No machine names, host names, user names or home paths in code, tests, docs or PRs.

## Comments

Write a comment only for something outside this repo that would trip up the next person: an engine quirk, a third-party bug, an external API's odd behavior. Everything else goes, doc comments included. A library that other people build against documents its public items. Reasons, history, review notes and issue numbers go in the commit message.

## Docs and skills

- Write a line only if an agent or user would make a mistake without it. Leave out implementation details.
- Check each claim you change against the code or the running product.
- Fix the wrong sentence in place. Don't add a note about what changed, or widen a nearby line to fit a new fact.
- A bullet is one statement. Steps are a numbered list.
- The README is for users: what it is, how to start, what they must know. About 50 lines.
- A verify skill shows how to drive each feature as a user and capture proof of what the user sees. It is not a test suite, a list of checks or a place for platform setup.

## Reproductions

A fix or a review finding starts with a reproduction: setup, steps, expected, actual, and proof from that run. Use steps and a setup a real user would have. A fault you had to force is not reproduced. "I reproduced it" is not a reproduction. If it did not reproduce, say what you tried.

## Tests

- Test what the product does, at the lowest level that catches the break. Start the whole program only for a critical user path or a connection the lower tests cannot see. Keep those few.
- When two tests prove the same thing, keep the lower one.
- Don't test the language, a library, a constant, or a value the test computes the way the code does.
- Fake only what we don't own, from recordings of the real thing. Add no test helpers to production code.
- For a bug fix, keep a test that fails on the original bug.
- Wait for a visible result. A sleep proves nothing.
- A test starts everything it needs. Its name claims no more than it checks.
- A review note on a test questions the whole test: what it tests, how, and why.
- A flaky test, or one built on a bad premise, goes to the owner with its cause. Don't rerun it, lengthen its wait or patch it.
