## What this changes

<!-- What does it do for someone using Liascape? Repeat the commits' `Changelog:` lines (`Added: …`, `Fixed: …`; `none` for
     internal work). Name the TODO item or issue it closes. -->

## How you checked it

<!-- The tests or probes you ran (CLAUDE.md § Verify your work), and what you looked at by eye.
     For a UI change: a screenshot or short clip. -->

## Checklist

- [ ] A user-visible change updates `README.md` where it already describes it
- [ ] A new setting applies live to the playing wallpaper
- [ ] A new UI element follows the checklist at the top of `.claude/rules/ui/design.md` (theme, glow, motion off, translucency)
- [ ] Each commit ends with its `Changelog:` line (CLAUDE.md § Hard rules), or `Changelog: none`
- [ ] Commit titles say what changed (CLAUDE.md § Hard rules); bodies say why and name the guard test
- [ ] Over 100 changed files? Split into stacked PRs, each opened against the one before (CodeRabbit reviews at most 100)
