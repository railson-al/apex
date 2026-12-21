# Changelog

## Unreleased

- The Files tab of the right-hand panel is now a proper file tree: folders and files have icons by type (Markdown, TypeScript, Python, Rust, images, locks, config files...) in their own colours, open folders draw a guide line down their children, one row is selected, and the whole tree works from the keyboard (arrows, Home, End, Enter, Space). Pressing a file that has changes shows its diff in the tab, with a button (or Escape) to go back to the tree exactly as it was; two buttons at the top collapse every folder or expand the ones already loaded and one level more, never node_modules, `target` and the like.
- When you start a conversation you choose where it works: in the project folder, on the branch you pick (the app runs `git switch`, and refuses while another conversation of the project is working in the folder), or in a new worktree with its own `apex/` branch. A bar under the message box shows the choice. A new worktree starts from the remote default branch (`origin/main`), updated first; if that fails nothing is created, and without a remote it starts from the local branch. Settings (Appearance) hold both defaults, the base also applies to board tasks, and each conversation can pick another branch as the base. Commits, diffs and pull-request files of a task are compared with the base it started from.
- The composer keeps Stop and Send on one row in a narrow window; the model and permission buttons shrink instead.
- Every dropdown in the app now looks and works like the model picker: one popover with the picker's rows and tick, a list that opens above the button when there is no room below, and the keyboard of a native select (arrows, Home, End, Enter, Space, Escape, typing a few letters). Escape inside a dialog closes only the open menu.
- The threads sidebar, the right-hand panel and the settings menu can be resized by dragging their edge (or with the arrow keys when focused; double click restores the width) and hidden with a button; Ctrl+B (Cmd+B on macOS) toggles the sidebar, except in the terminal, which keeps its own Ctrl+B. Width and state are remembered, and the chat never gets narrower than a usable minimum when the window is small.
- The settings button at the foot of the sidebar (and the board's rail) is now a gear, beside two new ones: a window with how much of each subscription is used (the last 5 hours and the week, with when each comes back), and a window that runs the official updater of Claude Code and Codex and refreshes the model list. Both ask the programs only when you open them or press a button; an update waits until no agent of that provider is working and holds back new ones while it runs.
- Agents run with full access by default: the app answers their permission requests itself, so a thread or task stops for you only at plan approval and at the end, with the PR. Requests that push or use `gh` still come to you, Searching and Planning stay read-only, and agents in the board's sandboxed stages run with git set to refuse pushes. Pick the default in Settings (Appearance), change it per thread or task in the composer ("Full access"), or press "Automatic mode" on a permission card, which also answers what is waiting.
- Desktop app: Tauri shell with a frameless window, remembered window size, `.deb` and AppImage packages.
- Closing the window while agents run keeps them going in the tray (the window and its browser are released); without agents the app quits. A second launch brings the window back.
- System notifications, also while in the tray, when a plan is ready, a PR is open, a permission is needed, a task fails or review sends it back too many times.
- Settings: type an API key again, sign in again to a disconnected account, and open the logs folder.
- The terminal shows "Terminal ended" with a button to open it again.
- App log file with daily rotation in `~/.apex/logs/app`.
- Engine and `apex` command line: conversations, a seven-stage board with plan approval, review rounds, reserve accounts and pull requests, all saved before they are shown.
- A stage fails, and says why, when the agent moved the project's default branch, locally or on `origin`. Review also fails when it changed the code instead of only reading it and running tests.
- A message sent to a task while its stage is ending, committing or publishing is no longer lost.
- Stop works while a task commits, pushes or opens its pull request, and a task stopped or interrupted there offers Resume. A returned task whose update was not published offers Resume instead of Merge.
- Removing a project, deleting all data and cleaning worktrees wait for what is going on in each thread, and nothing new starts in a project that is being removed.
- A task without a worktree never commits, opens a terminal or shows changes from your own checkout.
- Removing a worktree keeps it when it holds ignored files such as `.env`; ignored folders such as `node_modules/` do not count.
- Signing in twice to the same account starts one login only.
- Claude Code is also denied `git -C <dir> push` with no arguments.
- `apex` stops the agent on SIGTERM as on Ctrl+C, also while it asks for a permission.
- The tray icon shows up every time the window closes, not only the first.
- Accounts show their e-mail and plan, and can have a nickname and a color (Settings, Providers, Edit). The color mark, nickname and e-mail follow the account in the model picker, the conversation, the board, the stages tab and the thread cards, so two Claude subscriptions are easy to tell apart. The e-mail is never written to logs or to the data export.
- Signing in to a new account explains itself: if the browser does not open, the account row offers to open or copy the sign-in link (kept only in memory), and a login that times out, is refused or cannot start leaves a message with the reason and a way to try again, instead of the account silently disappearing. Cancelling is not a failure.
- A task sent back to work no longer offers to merge its old pull request while the new version is made and published; the app also refuses that merge.
- The model picked in a task is kept for the stage its next run starts in (the first stage before it starts, the one that Resume or a message runs, Implementation once it is in Done) and the picker shows the model that will really be used.
- A thread or task that waits in the queue can be stopped, and the places behind it move up. The thread screen offers Resume to a thread you stopped, like the board does.
- A task waits, with a plain note, before its first agent stage when the project has no commit, no remote or no `gh` program, instead of running every stage and failing when the pull request is opened. Resume checks again.
- The first message of a new thread is no longer lost when no model can be chosen (the accounts have no models yet, or the project only allows accounts that were disconnected): the text stays and a message says what to do. A plan change that fails stays a plan change.
- A task whose PR was merged but whose folder was kept (it has uncommitted changes) stays on the board with the folder's path, and the merge message says so.
