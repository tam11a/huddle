# Terminal board UX review, December 2026

A walk through huddle 1.0.0's terminal board, looking for places where it makes you work harder than it should. It started from three things the owner ran into: setting the work week meant typing day names, the stand-up's format can't be changed, and the board's background is lighter than the rest of huddle's look (the README art and huddle.tam11a.dev are near-black).

Part of the [huddle documentation](../README.md). The fixes are requirements FR-FACT-4 and FR-TUI-10 to FR-TUI-15 in the [functional requirements](../requirements/functional-requirements.md), scheduled as 1.1 in the [roadmap](../roadmap.md).

A terminal can't do everything a web page can, but it can do much more than a text prompt: toggles, steppers, pick lists, checklists and live previews are all ordinary in tools like lazygit, btop and k9s. The rule for 1.1: **you never type what you could pick**, and you never have to know a config key's spelling.

## Findings

Ranked by how often you hit them and how much they cost each time.

| # | Where | What happens | Why it hurts | Fix |
|---|---|---|---|---|
| 1 | Settings: work week | `workdays` opens a text prompt; you type `mon, tue, wed, thu, fri` | You must know the spelling and the separator; a typo is refused only after you press enter | Seven toggles, Mon to Sun, `space` or `1`–`7` flips one (FR-TUI-10) |
| 2 | Settings: every value without a fixed set | `focus_minutes`, `timer_cap_hours`, `end_of_day`, `definition_of_done` and `db` are all free-text prompts | The limits (1 to 600 minutes, 1 to 24 hours, `HH:MM`) are invisible until a value is refused | A stepper for numbers and times (`←` `→`, shift for bigger steps, the range shown), a list editor for the Definition of Done, a checked path for the board file (FR-TUI-10) |
| 3 | Stand-up | The format is fixed: Yesterday, Today, Blockers, Markdown bold, in one code block | Teams use other headings ("Done / Doing / Stuck"), other chat tools (Slack doesn't read `**bold**`), or want ids and time spent | A stand-up format in settings: headings, their order, style, what each line includes, with a live preview (FR-FACT-4) |
| 4 | Stand-up on the board | `s` draws its own list of facts, which differs from what Claude writes, and it can't be copied | Two different stand-ups; you still have to ask Claude to get one to paste | `s` shows the stand-up in your format, and `y` copies it (FR-TUI-11) |
| 5 | Settings screen layout | Rows show raw config keys (`timer_cap_hours`), booleans as `true`/`false`, no explanation, no groups; `enter` cycles a choice without showing the others; nothing resets a value | You need the config file's comments to know what a row does or what it can be | Plain names, a one-line description of the selected row, groups (GitHub and updates, Look, Time, Work week, Board), on/off switches, every choice visible, `r` resets to the default (FR-TUI-10) |
| 6 | Settings screen bug | A long board-file path pushes "(default)" onto a line of its own | The list looks broken on any machine with a long home path | Cut the path in the middle (`/home/…/huddle/scrum.db`) and keep the full path in the selected row's description (FR-TUI-10) |
| 7 | Background | The board paints Catppuccin Mocha's base, `#1E1E2E`; panels are the same colour as the background | Next to the README art and the website (`#0B0B10`) it looks grey and flat | A darker default with surfaces lifted a step above it, and an option to keep the terminal's own background (FR-TUI-12) |
| 8 | Task prompts | Project, tags, due date and points are free text; the project prompt lists known slugs in its label but you still type one | Typing a slug or date form from memory, and a refusal only after enter | Pick lists for project and tags (type to filter, new ones still allowed), quick choices for due dates (today, tomorrow, Friday, next week, none) with the parsed date shown as you type (FR-TUI-13) |
| 9 | Fields the board can't set | Sprint, repeat rule, dependencies, parent and acceptance criteria can only be set through Claude or the CLI; the task page can only tick criteria | "Usable without Claude" (PR-5) stops at the fields that need the most care | Edit every task field from the task page, each with the right picker (FR-TUI-14) |
| 10 | Adding a task | `a` asks for a title only; due, priority and project take three more keys afterwards | A task added in a hurry stays half-filled | Quick syntax in the title: `Fix login !high @web due:fri #bug`, with what it understood shown before you press enter (FR-TUI-13) |
| 11 | Discoverability | The footer's key list is cut off on narrow terminals (`… r report S`), and `?` is a long list | New users don't find `,`, `S` or `D` | A command palette on `:` (type to find any action, with its key shown), and a footer that drops the least-used keys first instead of cutting mid-word (FR-TUI-15) |
| 12 | Mouse | A click picks a task and the wheel scrolls; nothing else is clickable | The footer and settings rows look like buttons but aren't | Clickable footer actions, settings rows, switches and choices (FR-TUI-15) |

## What stays as it is

- Keys stay the primary way in; every new picker also works without a mouse.
- The config file stays the source of truth. Every editor saves through `config::set`, which keeps comments and refuses a value that wouldn't read.
- `NO_COLOR`, the mono theme and the 16- and 256-colour fallbacks keep working; a darker background must still give every text colour 4.5:1 contrast (NFR-A11Y-4), and meaning still never rests on colour alone (NFR-A11Y-2).

## Build plan

Planned for the weekend of 19–20 December 2026, as 1.1 on its own branch, one commit per step. Each step leaves the board working, so the weekend can stop after any of them. Steps 1 to 3 are the ones the owner asked for first; 4 to 7 can move to a later weekend.

| # | Step | Touches | Done when |
|---|---|---|---|
| 1 | **Darker background** (FR-TUI-12). New near-black base `#0B0B10` and a lifted surface for panels and the selected card; `background = dark \| terminal` in the config (`terminal` paints no background). Recheck 4.5:1 for every text colour on the new base, and the 256- and 16-colour mappings | `ui.rs` palette (`BASE`, `SURFACE`, `paint`, `xterm256`), `config.rs` key and template, the contrast test in `ui.rs` | The contrast test passes on the new base; a site frame (`cargo test site_frames -- --ignored`) matches the website's black |
| 2 | **Settings editors** (FR-TUI-10). `config::kind` grows into a spec per key: name, group, description, type (switch, choice, stepper with range and step, time, days, list, path) and default. The settings screen draws from it; `enter`, `space`, `←` `→`, `1`–`7` and `r` act by type. The Definition of Done gets a small list editor (`a` add, `e` edit, `x` remove, `J` `K` reorder). Cut long values in the middle. Everything still saves through `config::set` | `config.rs` (`kind` → spec), `tui.rs` (`settings_key`, `choices`, `save_setting`), `ui.rs` (`settings`) | Every setting changes without a text prompt except the board file and a DoD line; the existing settings test grows a case per type; no row wraps at 80 columns |
| 3 | **Stand-up format** (FR-FACT-4, FR-TUI-11). Config keys: `standup_sections` (headings in order, e.g. `["Yesterday", "Today", "Blockers"]`), `standup_style` (`markdown`, `slack`, `teams`, `plain`), `standup_include` (`ids`, `projects`, `time`, `commits`, `pull_requests`), `standup_empty`, `standup_intro`. One renderer in `board.rs` turns `facts` into text; `huddle standup` prints it, `facts` returns it as `formatted` for Claude, the skill's stand-up ritual uses it word for word, and `s` on the board shows it with `y` to copy (OSC 52). The settings screen gets a stand-up group with a live preview from your own board | `board.rs` (next to `standup` and `facts_from`), `cli.rs`, `mcp.rs` (`facts` output), `skills/scrum/SKILL.md`, `tui.rs` + `ui.rs` (`standup`, settings preview) | The same text from the board, the CLI and Claude; a test per style; the skill no longer hard-codes the three headings |
| 4 | **Pickers in task prompts** (FR-TUI-13). A filtered pick list for project and tags; quick choices plus a live "→ Fri 19 Dec" for due dates; quick syntax on `a` (`!high @web due:fri #bug`), parsed by the same date and priority parsers the CLI uses | `tui.rs` (`ask`, `type_into`, `submit`), `ui.rs` (`prompt`) | Adding a full task takes one line; a wrong word is shown before `enter`, not refused after |
| 5 | **Every field on the task page** (FR-TUI-14). Sprint, repeat, dependencies, parent and acceptance criteria, each with the step 4 pickers | `tui.rs` (task page keys), `ui.rs` (task page) | No field needs Claude or the CLI |
| 6 | **Command palette and footer** (FR-TUI-15). `:` opens a filtered list of every action with its key; the footer drops the least-used keys first | `tui.rs`, `ui.rs` (`footer`) | The footer never cuts a word at 80 columns |
| 7 | **Mouse** (FR-TUI-15). Clickable footer actions, settings rows, switches and choices, through the existing hit list (`s.hits`) | `tui.rs`, `ui.rs` | Everything a key does on those screens, a click does too |

Then: update the README's key table and settings section, the functional requirements' statuses, the CHANGELOG, redraw the site frames, and release 1.1.0 the way [releasing](../releasing.md) says.

**Decide before starting:** whether `background = dark` stays Catppuccin-based (Mocha's `crust`, `#11111B`, keeps the palette's family) or goes to the website's `#0B0B10`. The plan assumes the website's.
