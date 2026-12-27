# The component boards

The owner's designs for sash-ui's shared parts (2026-12-26). They are pictures of what is
wanted, not of what is built: docs/design.md has the values the code follows, and
docs/components-investigation.md compares the two.

| Board | What is on it | Picture |
| --- | --- | --- |
| [70](70-foundations.html) | Colours, type, distances, corners, icons, states, motion | [img](img/70-foundations.png) |
| [71](71-controls.html) | Buttons and choices | [img](img/71-controls.png) |
| [72](72-fields.html) | Fields and pickers | [img](img/72-fields.png) |
| [73](73-lists-and-pages.html) | Window bar, page, rows, lists, tabs, path | [img](img/73-lists-and-pages.png) |
| [74](74-messages.html) | Menus, dialogs and messages | [img](img/74-messages.png) |
| [75](75-making-a-new-app.html) | A new app, the whole library, the build order, the six rules | [img](img/75-making-a-new-app.png) |
| [88](88-files-menus-dialogs.html) | Files: menus, Properties, compress and extract (built, 2026-12-25; "Kind" and "Show in groups" since 2026-12-27) | [img](img/88-files-menus-dialogs.png) |
| [89](89-window-bar.html) | One window bar for every app (built, 2026-12-25) | [img](img/89-window-bar.png) |
| [94](94-files-groups.html) | Files: groups that follow the sorting, with the group heading (built, 2026-12-27) | [img](img/94-files-groups.png) |

Numbers in the boards' text are logical pixels. Boards 70 to 75 are drawn at 1.5 times
that; the pictures here are half of a 2x rendering of each whole board.

The labels on the boards ("In sash-ui", "Only inside apps today", "New") are from commit
b435bed. The investigation says what is true now.

These are still copies. The export's scripts are gone, so the pages open without a network
and nothing on them moves or can be pressed. Changed from what the owner sent:

- Board 89's background photo is a plain colour: its licence is not known.
- Three app pictures whose licence is not stated (Telegram and Steam on 73, a folder on 89)
  are plain circles. The other four are Sash's own app icons.
- The background photo of 88 and 94 is a plain colour too, and their pictures of files and
  folders are two plain shapes: the licence of the ones sent is not stated.
- The people, addresses, files and networks on the boards are made up.

`shared/` holds DM Sans (SIL Open Font License 1.1, text in `shared/LICENSES.txt`) and the
icons. Everything else is Apache-2.0 like the rest of the repository.
