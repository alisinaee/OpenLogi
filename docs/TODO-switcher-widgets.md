# Switcher widgets — todo list with open-source leads

Status: backlog, nothing built. Researched on 2026-11-10 by three web searches.
Numbers match the 50-widget list. "Lead" is a free open-source project or data
source to call, port, or read. Facts marked *(unverified)* were not confirmed on
the project's own page; check them before relying on them. Last-commit dates
were not captured for any project: check activity before adopting one.

## Rules for whoever builds these

- OpenLogi is MIT/Apache-2.0. **GPL code may not be copied in.** A GPL tool may
  only be called as a separate program the user installed, or read for ideas.
- OpenLogi promises local-first and no network. **Every widget that calls the
  internet is opt-in, off by default, and says which host it contacts.**
- **Never read another app's credentials, tokens or browser cookies** without an
  explicit per-widget consent screen. Several AI-usage leads do exactly this.
- A widget that depends on an external CLI shows "Install <tool>" when the tool
  is missing; it never installs anything itself.
- Destructive tiles (Empty Trash, Quit all, Restart) always confirm first.
- Prefer a script-widget recipe over native code. Native only where the widget
  needs live controls.

## Build route per widget

| Route | Meaning |
|---|---|
| **Recipe** | A ready-made script-widget entry; no new Rust beyond the recipe |
| **Native** | New code in the agent (sampling) and the card (drawing) |
| **External** | Calls a tool the user installs |

## Mac control

- [ ] **1. Volume and output** — Native (CoreAudio). Leads:
  [switchaudio-osx](https://github.com/deweller/switchaudio-osx) (MIT, CLI, switch and mute; volume not confirmed),
  [soundctl](https://github.com/graysoncash/soundctl) (MIT, Swift, small and young).
- [ ] **2. Mic mute and "in use" dot** — Native. Reference:
  [kurama/mute](https://github.com/kurama/mute) (MIT) reads
  `kAudioDevicePropertyDeviceIsRunningSomewhere`. Shows that the mic is active, not which app.
- [ ] **3. Brightness** — External for monitors:
  [m1ddc](https://github.com/waydabber/m1ddc) (MIT, CLI, Apple Silicon only).
  Reference: [MonitorControl](https://github.com/MonitorControl/MonitorControl) (MIT, no CLI),
  [Lunar](https://github.com/alin23/Lunar) (MIT). Works only on monitors with DDC.
- [ ] **4. Dark mode toggle** — Recipe (AppleScript via System Events).
- [ ] **5. Focus / Do Not Disturb** — Recipe through Apple Shortcuts. No working
  direct API was found: [do-not-disturb-cli](https://github.com/sindresorhus/do-not-disturb-cli)
  is archived and broken on macOS 11+;
  [macos-focus-mode](https://github.com/arodik/macos-focus-mode) uses Shortcuts and
  cannot pick a named mode. Plan: ship two Shortcuts and run them with `/usr/bin/shortcuts`.
- [ ] **6. Keep awake** — Recipe. Built-in `caffeinate -dimsu -t <seconds>`; the tile
  starts it and kills it. No project needed.
- [ ] **7. Wi-Fi** — Native (CoreWLAN) for name and signal. Switching networks is weak:
  [macos-wifi](https://github.com/chbrown/macos-wifi) (MIT) says association is unreliable.
  Build name and signal first; treat "switch network" as a later item.
- [ ] **8. Bluetooth devices** — External for connect/disconnect:
  [BluetoothConnector](https://github.com/lapfelix/BluetoothConnector) (MIT),
  [blueutil](https://github.com/toy/blueutil) (license not shown on page: check).
  **No lead found for device battery level**; needs its own investigation (IOKit registry).
- [ ] **9. Display layout** — External:
  [displayplacer](https://github.com/jakehilborn/displayplacer) (MIT, CLI; resolution,
  arrangement, mirroring; output format changed in v1.4.0). No Night Shift lead found.
- [ ] **10. Lock, sleep, restart** — Recipe. `pmset sleepnow`; `pmset displaysleepnow`
  sleeps only the display. Lock-screen command *(unverified)*. Restart confirms first.
- [ ] **11. Empty Trash / eject** — Recipe. Finder AppleScript (Automation prompt,
  irreversible: confirm); `diskutil eject /Volumes/NAME`.
- [ ] **12. Desktop icons / hidden files** — Recipe. `defaults write com.apple.finder
  CreateDesktop` / `AppleShowAllFiles`, then `killall Finder` *(check on current macOS)*.

## Windows and spaces

- [ ] **13. Window layouts** — Recipe calling the user's own `wm` CLI.
- [ ] **14. Snap window** — Native (Accessibility API, already granted). Reference:
  [Rectangle](https://github.com/rxhanson/Rectangle) (license not shown on page: check).
- [ ] **15. Spaces strip** — Hard. [yabai](https://github.com/koekeishiya/yabai) controls
  native Spaces but some features need SIP partly disabled; do not require that.
  [AeroSpace](https://github.com/nikitabobko/AeroSpace) (MIT) avoids native Spaces
  entirely. Start with what OpenLogi's existing space actions already do.
- [ ] **16. Hide others / show desktop** — Recipe (System Events, Automation prompt).
- [ ] **17. Quit all apps** — Recipe, with a keep-list and a confirmation (unsaved work).

## System status

- [ ] **18. Top processes** — Native. Lead: Rust crate
  [sysinfo](https://github.com/GuillaumeGomez/sysinfo) (MIT). Confirm per-process CPU on macOS.
- [ ] **19. Memory pressure** — Native via `sysinfo`; built-in `memory_pressure` as a check.
- [ ] **20. Battery health** — Native, read from `ioreg`. Reference:
  [macos-battery-exporter](https://github.com/jimeh/macos-battery-exporter) (MIT, tiny).
- [ ] **21. Temperature and fans** — Lead:
  [macmon](https://github.com/vladkens/macmon) (MIT, **Rust**, Apple Silicon, no sudo,
  uses a private API). Reference: [Stats](https://github.com/exelban/stats) (MIT, SMC).
  Intel support not confirmed. A private API can break on a macOS update.
- [ ] **22. Disk space** — Existing storage widget plus "open large folders" via
  [dua-cli](https://github.com/Byron/dua-cli) (MIT, Rust).
- [ ] **23. Network speed and data today** — Extend the existing network widget; keep a
  daily counter in the agent. No verified lead for the daily total.
- [ ] **24. Uptime and updates** — Recipe (`uptime`, `softwareupdate -l`; the second is slow).

## Prices and money (all opt-in network)

- [ ] **25. Crypto** — [CoinGecko Demo API](https://docs.coingecko.com/docs/errors-and-rate-limits.md):
  free key, about 100 calls/min per current docs. Commercial and attribution terms unchecked.
- [ ] **26. Stocks** — [Twelve Data](https://support.twelvedata.com/en/articles/5194820-api-credits-limits):
  free key, 8 credits/min, 800/day. Finnhub and Alpha Vantage look personal-use only *(unverified)*.
- [ ] **27. Currency** — [Frankfurter](https://frankfurter.dev/docs/): no key, central-bank
  reference rates, not live. **Iranian free-market rate: no reliable free API with clear
  terms.** [AlanChand](https://alanchand.com/en/media/api) is the most official-looking
  (token, terms unchecked); Bonbast is a scraper. Decide after reading AlanChand's terms.
- [ ] **28. Gold and oil** — Oil: [EIA Open Data](https://www.eia.gov/opendata/) (free key).
  Gold: metalcharts.org claims 1,000 requests/month *(unverified)*.
- [ ] **29. Product price watch** — Do not build a scraper. Call a user-run
  [changedetection.io](https://github.com/dgtlmoon/changedetection.io) (Apache-2.0) over its local REST API.
- [ ] **30. Subscription renewals** — No lead. A plain TOML list in the config; native tile.
- [ ] **Weather** — [Open-Meteo](https://open-meteo.com/en/terms): no key, but
  **non-commercial use only**. Fine for a free open-source app; re-check if that changes.

## AI tools: usage and limits

Only item 32 has a data source documented by its provider. Everything else here
depends on undocumented endpoints, stored tokens or browser cookies.

- [ ] **31. Claude Code limits** — References:
  [claude-code-stats](https://github.com/dmelo/claude-code-stats) (MIT),
  [clabar](https://github.com/Magir/clabar) (BSD-2-Clause). Both read Claude Code's stored
  credentials and call an undocumented usage endpoint. **Decision needed before building.**
- [ ] **32. Claude API spend** — Official
  [Usage and Cost API](https://platform.claude.com/docs/en/manage-claude/usage-cost-api).
  Needs an organisation Admin key; not available to individual accounts.
- [ ] **33. Codex usage** — Reference: [CodexBar](https://github.com/steipete/CodexBar) (MIT, Swift).
- [ ] **34. Cursor usage** — CodexBar reads browser session cookies. No clean source.
- [ ] **35. Antigravity / Gemini quota** — Reference:
  [ai-limits](https://github.com/lenadweb/ai-limits) (MIT, tiny). For Antigravity it runs the
  `agy` CLI's own usage command, which is the cleanest route in this group *(confirm the flag)*.
- [ ] **36. All AI limits in one tile** — Cheapest route: if the user runs
  [CodexBar](https://github.com/steipete/CodexBar),
  [ClaudeBar](https://github.com/tddworks/ClaudeBar) (Apache-2.0) or openusage, show what
  that tool exposes instead of re-implementing each provider. Check whether any has a CLI or file output.
- [ ] **37. Running agents** — The search reported an official `claude agents --json`
  command *(unverified: confirm it exists in the installed version)*. Fallback references:
  [claude-status](https://github.com/gmr/claude-status) (BSD-3-Clause) and
  [nudgy](https://github.com/Hamma111/nudgy) (MIT), both driven by Claude Code hooks.
- [ ] **38. Session tokens and cost** — External: [ccusage](https://github.com/ryoppippi/ccusage)
  (MIT) reads `~/.claude/projects/**/*.jsonl`. Local files only; cost is an estimate.
  **Best first AI widget: local data, no credentials.**

## Developers

- [ ] **39. Git status** — Recipe (`git status --porcelain=v2 --branch` for a chosen repo).
- [ ] **40. Pull requests** — Recipe on `gh` (`review-requested:@me`). Reference:
  [gh-dash](https://github.com/dlvhdr/gh-dash) (MIT).
- [ ] **41. CI status** — Recipe on `gh run list`.
- [ ] **42. Local ports** — Recipe on built-in `lsof -iTCP -sTCP:LISTEN`. Reference:
  [lsoff](https://github.com/yutat23/lsoff) (MIT, Go). Kill confirms first.
- [ ] **43. Docker containers** — Recipe on `docker ps` / `start` / `stop`.
- [ ] **44. Dev servers** — Native: saved commands with start, stop, open. No lead needed.
- [ ] **45. Simulators** — Recipe (`xcrun simctl list`, `emulator -list-avds`).
- [ ] **46. Service status** — Opt-in network. Public status JSON, verified:
  `https://www.githubstatus.com/api/v2/status.json`,
  `https://status.npmjs.org/api/v2/status.json`,
  `https://status.claude.com/api/v2/summary.json`.

## Daily life

- [ ] **47. Next event** — Native (EventKit, Calendar permission). No CLI extracts meeting
  links; write about 30 lines: next event, then match `zoom.us`, `meet.google.com`,
  `teams.microsoft.com` in notes, URL and location. icalPal is GPL-3.0: do not copy.
- [ ] **48. Reminders** — External: [remindctl](https://github.com/steipete/remindctl)
  (MIT, macOS 14+; `remindctl today`, `remindctl complete <id>`), or native EventKit.
- [ ] **49. Timer / Pomodoro** — Native, small. No project is worth using.
- [ ] **50. Clipboard history** — Native. Reference: [Maccy](https://github.com/p0deje/Maccy)
  (MIT). **Must skip** pasteboard types `org.nspasteboard.ConcealedType`, `TransientType`
  and `AutoGeneratedType`, so passwords are never stored.
- [ ] **Now playing controls** — macOS 15.4 restricted the old route. Lead:
  [mediaremote-adapter](https://github.com/ungive/mediaremote-adapter) (BSD-3-Clause),
  which depends on a workaround the author says may change.
  nowplaying-cli is GPL-3.0: do not copy.

## Suggested order

1. **Recipes that need nothing new:** 4, 6, 10, 11, 12, 13, 16, 24, 39, 40, 41, 42, 43, 45.
2. **Local, native, no network, no private API:** 1, 2, 14, 18, 19, 20, 44, 47, 49, 50.
3. **External tool, user installs it:** 3, 8, 9, 22, 38, 48.
4. **Opt-in network:** 25, 26, 27, 28, 46, weather.
5. **Needs a decision first (private APIs or credentials):** 15, 21, 31, 33, 34, 35, 36, now-playing controls.

## Open questions for the owner

- Is reading another tool's stored login acceptable for the AI-limit widgets (31, 33–35)?
- Is a private-API dependency acceptable for temperature (21) and now-playing controls?
- Does OpenLogi stay non-commercial? Open-Meteo and several price APIs depend on it.
- Which Iranian rial source, if any, is acceptable (27)?
