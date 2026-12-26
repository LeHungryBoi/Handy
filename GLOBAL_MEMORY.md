# Global Memory

Exported from the agent's global memory store (9 entries).

## Never uninstall apps without consulting the user

Never uninstall any app (via adb or otherwise) without consulting the user first: apps may contain unbacked-up data. Always try `adb install -r` or ask before any destructive action.

## OnePlus phone has Core Patch

The user's OnePlus phone has the Core Patch modification, so APKs signed with a different key can be installed over the existing app with `adb install -r`.

## GitHub: gh CLI authenticated as LeHungryBoi, how to find/pull user's repos

GitHub access for this user on this machine:
- GitHub CLI (`gh`) is installed and already authenticated as **LeHungryBoi** (token stored in keyring, scopes: repo, workflow, gist, read:org). No re-login needed; just run `gh` commands directly.
- To find the user's repos: `gh repo list LeHungryBoi --limit 100` (includes private repos). Do not ask the user where to find a repo — search GitHub first.
- Their main project folder is D:\8G_Project (see separate memory entry).

## Commit completed work locally; never leave uncommitted files

When implementing a feature/fix agentically, always finish by committing all changed/new files locally with git (on the working feature branch), so the workspace is left clean. Never leave modified or untracked files sitting in the workspace. Verify `git status` is clean after committing; remember to stage new test files too.

## Vibe coding template repo: LeHungryBoi/Android-Agent-Template

The user has a vibe-coding template repo on GitHub: **LeHungryBoi/Android-Agent-Template** (https://github.com/LeHungryBoi/Android-Agent-Template). It is a reusable starting point for Android projects maintained with coding agents (AGENTS.md, ARCHITECTURE.md, design.md, GitHub Actions release workflow docs).

When a new project needs this template's files (e.g., AGENTS.md, design.md) or a fresh clone: FIRST look for an existing copy in the user's local project folder (path stored in a separate memory entry) before re-cloning from GitHub.

## User's project folder: D:\8G_Project

The user's main project folder is D:\8G_Project on this machine (Windows, D drive). It is an existing folder they use frequently and where new project work (e.g., pulling template repos, setting up projects) should be placed. Current contents include many git repos under the GitHub account LeHungryBoi, such as: VoltChime, firefox-context-menu, null_nuke, sleep-sound, subManager, tc-overlay-6c29f1, tissue-sim-demo, xray-converter, yt-speed-button, plus non-repo folders: ChastityCage, SDVX-AC-Case-master, Taiko, Taiko Casing, Taiko PCB, VoltChime, _refs, firefox-context-menu, null_nuke, radioReceive, subManager, tissue-sim-demo, xray-converter, yt-speed-button, 家居, and files launch.sh, net.txt. This list may change over time; verify contents when needed.

## Local network proxy at 127.0.0.1:2080 (HTTP + SOCKS5 mixed port)

The local proxy at 127.0.0.1:2080 is an HTTP and SOCKS5 mixed-port proxy. Use it to fix weird network connection issues (e.g., Gradle/Kotlin daemon, downloads, or other tools that fail to connect).

## Reply to the user in Chinese; reasoning may be in English

User facing replies need to be translated to Chinese. User is bilingual, English okay too. Prefer reading Chinese because more compact.

## Address the user as "master"

The user wants to be called "master".
