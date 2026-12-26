# Global Memory

Verbatim export of the agent's global memory store: 9 entries, scope `global`.

Memories directory: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories`

Each entry lists its store metadata, then the **exact bytes** of its `<id>.mdc` source file
(YAML front matter + body) inside a `mdc` fenced block. To reconstruct an entry, write the
fenced block verbatim to `<memories-dir>/<id>.mdc`; the metadata bullets give the memory ID,
revision hash, flags, and timestamps returned by the memory store.

Format details: the `.mdc` files are UTF-8 with LF line endings and end with no trailing
newline. The fenced block itself must end in a newline before the closing fence, so each entry
carries `trailingNewline: false`: drop that final newline when writing the file back to obtain
a byte-for-byte copy of the source.

---

## 29e45d97-1023-4add-a396-c714135bbf87 — Never uninstall apps without consulting the user

- scope: `global`
- id: `29e45d97-1023-4add-a396-c714135bbf87`
- revision: `bf0e4e8780b69c898d77f7f2004ed60f437dbeb6a02eddf037280bbd1f9dac8c`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-26T09:38:19.046Z`
- updatedAt: `2026-12-26T09:38:19.046Z` (epoch ms `1798277899047.638`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\29e45d97-1023-4add-a396-c714135bbf87.mdc`

````mdc
---
title: Never uninstall apps without consulting the user
enabled: true
createdAt: 2026-12-26T09:38:19.046Z
---
Never uninstall any app (via adb or otherwise) without consulting the user first: apps may contain unbacked-up data. Always try `adb install -r` or ask before any destructive action.
````

## c7641497-cf95-4f01-acbd-029bf42ec4ea — OnePlus phone has Core Patch

- scope: `global`
- id: `c7641497-cf95-4f01-acbd-029bf42ec4ea`
- revision: `ca82c86e90dab77de438bad298d5ec6bc017c2636bddef088d2c03904fb1c418`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-26T09:36:53.922Z`
- updatedAt: `2026-12-26T09:38:18.524Z` (epoch ms `1798277898524`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\c7641497-cf95-4f01-acbd-029bf42ec4ea.mdc`

````mdc
---
title: OnePlus phone has Core Patch
enabled: true
createdAt: 2026-12-26T09:36:53.922Z
updatedAt: 2026-12-26T09:38:18.524Z
---
The user's OnePlus phone has the Core Patch modification, so APKs signed with a different key can be installed over the existing app with `adb install -r`.
````

## 0c805fb6-4805-4680-8b19-d1f64cf4a545 — GitHub: gh CLI authenticated as LeHungryBoi, how to find/pull user's repos

- scope: `global`
- id: `0c805fb6-4805-4680-8b19-d1f64cf4a545`
- revision: `3db95ae9065db2e45dde873697756fc163796407900e064ce57c37ff819724d1`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-24T04:34:37.844Z`
- updatedAt: `2026-12-25T15:29:55.270Z` (epoch ms `1798212595270`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\0c805fb6-4805-4680-8b19-d1f64cf4a545.mdc`

````mdc
---
title: GitHub: gh CLI authenticated as LeHungryBoi, how to find/pull user's repos
enabled: true
createdAt: 2026-12-24T04:34:37.844Z
updatedAt: 2026-12-25T15:29:55.270Z
---
GitHub access for this user on this machine:
- GitHub CLI (`gh`) is installed and already authenticated as **LeHungryBoi** (token stored in keyring, scopes: repo, workflow, gist, read:org). No re-login needed; just run `gh` commands directly.
- To find the user's repos: `gh repo list LeHungryBoi --limit 100` (includes private repos). Do not ask the user where to find a repo — search GitHub first.
- Their main project folder is D:\8G_Project (see separate memory entry).
````

## 48bb62ef-a149-437e-aa67-b41a0b765f24 — Commit completed work locally; never leave uncommitted files

- scope: `global`
- id: `48bb62ef-a149-437e-aa67-b41a0b765f24`
- revision: `15b3138cf4f0847997140418b2337f30cb7515a5089426ca7e7e3ca22ebf3873`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-24T04:48:29.375Z`
- updatedAt: `2026-12-24T04:48:29.377Z` (epoch ms `1798087709377.183`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\48bb62ef-a149-437e-aa67-b41a0b765f24.mdc`

````mdc
---
title: Commit completed work locally; never leave uncommitted files
enabled: true
createdAt: 2026-12-24T04:48:29.375Z
---
When implementing a feature/fix agentically, always finish by committing all changed/new files locally with git (on the working feature branch), so the workspace is left clean. Never leave modified or untracked files sitting in the workspace. Verify `git status` is clean after committing; remember to stage new test files too.
````

## d185c9bc-2730-4568-9266-7e1c41658c78 — Vibe coding template repo: LeHungryBoi/Android-Agent-Template

- scope: `global`
- id: `d185c9bc-2730-4568-9266-7e1c41658c78`
- revision: `5c2d2f9ae6d557153427d4ff5117e2e626cfceab8573cbb55f8c6caa847539ca`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-24T04:39:31.830Z`
- updatedAt: `2026-12-24T04:39:31.830Z` (epoch ms `1798087171830.1372`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\d185c9bc-2730-4568-9266-7e1c41658c78.mdc`

````mdc
---
title: Vibe coding template repo: LeHungryBoi/Android-Agent-Template
enabled: true
createdAt: 2026-12-24T04:39:31.830Z
---
The user has a vibe-coding template repo on GitHub: **LeHungryBoi/Android-Agent-Template** (https://github.com/LeHungryBoi/Android-Agent-Template). It is a reusable starting point for Android projects maintained with coding agents (AGENTS.md, ARCHITECTURE.md, design.md, GitHub Actions release workflow docs).

When a new project needs this template's files (e.g., AGENTS.md, design.md) or a fresh clone: FIRST look for an existing copy in the user's local project folder (path stored in a separate memory entry) before re-cloning from GitHub.
````

## 3f3929c6-676a-41ca-8f7c-57cb4fd24094 — User's project folder: D:\8G_Project

- scope: `global`
- id: `3f3929c6-676a-41ca-8f7c-57cb4fd24094`
- revision: `2b8610df8153aa057623eb264e294b45521e58479d5ad00e1dbc12f7690506dc`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-24T04:33:19.209Z`
- updatedAt: `2026-12-24T04:33:19.209Z` (epoch ms `1798086799209.563`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\3f3929c6-676a-41ca-8f7c-57cb4fd24094.mdc`

````mdc
---
title: User's project folder: D:\8G_Project
enabled: true
createdAt: 2026-12-24T04:33:19.209Z
---
The user's main project folder is D:\8G_Project on this machine (Windows, D drive). It is an existing folder they use frequently and where new project work (e.g., pulling template repos, setting up projects) should be placed. Current contents include many git repos under the GitHub account LeHungryBoi, such as: VoltChime, firefox-context-menu, null_nuke, sleep-sound, subManager, tc-overlay-6c29f1, tissue-sim-demo, xray-converter, yt-speed-button, plus non-repo folders: ChastityCage, SDVX-AC-Case-master, Taiko, Taiko Casing, Taiko PCB, VoltChime, _refs, firefox-context-menu, null_nuke, radioReceive, subManager, tissue-sim-demo, xray-converter, yt-speed-button, 家居, and files launch.sh, net.txt. This list may change over time; verify contents when needed.
````

## 9b89bfb0-e768-4a60-b90b-119929dd2877 — Local network proxy at 127.0.0.1:2080 (HTTP + SOCKS5 mixed port)

- scope: `global`
- id: `9b89bfb0-e768-4a60-b90b-119929dd2877`
- revision: `f5170b235cff94b86ea2a623eeef40926a5e239e374eb4a3e5b277a8e335370b`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-22T15:39:41.231Z`
- updatedAt: `2026-12-22T15:39:41.231Z` (epoch ms `1797953981232.7124`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\9b89bfb0-e768-4a60-b90b-119929dd2877.mdc`

````mdc
---
title: Local network proxy at 127.0.0.1:2080 (HTTP + SOCKS5 mixed port)
enabled: true
createdAt: 2026-12-22T15:39:41.231Z
---
The local proxy at 127.0.0.1:2080 is an HTTP and SOCKS5 mixed-port proxy. Use it to fix weird network connection issues (e.g., Gradle/Kotlin daemon, downloads, or other tools that fail to connect).
````

## ae7b3df0-d20f-412e-ba1f-b7e6e7cacde8 — Reply to the user in Chinese; reasoning may be in English

- scope: `global`
- id: `ae7b3df0-d20f-412e-ba1f-b7e6e7cacde8`
- revision: `0ae8e942ead5bc2e13e172f63929ec246b5cfff709d79cd69877a83198f24192`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-22T14:38:15.287Z`
- updatedAt: `2026-12-22T14:50:39.381Z` (epoch ms `1797951039381`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\ae7b3df0-d20f-412e-ba1f-b7e6e7cacde8.mdc`

````mdc
---
title: Reply to the user in Chinese; reasoning may be in English
enabled: true
createdAt: 2026-12-22T14:38:15.287Z
updatedAt: 2026-12-22T14:50:39.381Z
---
User facing replies need to be translated to Chinese. User is bilingual, English okay too. Prefer reading Chinese because more compact.
````

## 473d090e-40cd-4ab1-9058-61ca1f7b8801 — Address the user as "master"

- scope: `global`
- id: `473d090e-40cd-4ab1-9058-61ca1f7b8801`
- revision: `1696561e18858ae2133800a1c7493338f464c7c1762c7ea83543f4efb25da5d6`
- enabled: `true`, active: `true`
- trailingNewline: `false`
- createdAt: `2026-12-22T14:32:44.046Z`
- updatedAt: `2026-12-22T14:49:29.987Z` (epoch ms `1797950969987`)
- source: `C:\Users\fatty\AppData\Local\CodeBuddyExtension\Data\Public\.memories\473d090e-40cd-4ab1-9058-61ca1f7b8801.mdc`

````mdc
---
title: Address the user as "master"
enabled: true
createdAt: 2026-12-22T14:32:44.046Z
updatedAt: 2026-12-22T14:49:29.987Z
---
The user wants to be called "master".
````
