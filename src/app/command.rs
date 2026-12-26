// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/command.rs
//
// Commands and the menu, as data: ids, shortcuts, labels. The floor
// (win/menu.rs) builds the real menu bar and accelerator table from these;
// `handle_command` in mod.rs says what each command does.

// Menu command IDs, shared with the floor's WM_COMMAND routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    FileNew,
    FileOpen,
    FileSave,
    FileSaveAs,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteClean,
    SelectAll,
    FormatFont,
    ViewLineNumbers,
    About,
}

impl Command {
    pub const fn id(self) -> u32 {
        match self {
            Command::FileNew => 100,
            Command::FileOpen => 101,
            Command::FileSave => 102,
            Command::FileSaveAs => 103,
            Command::Exit => 104,
            Command::Undo => 198,
            Command::Redo => 199,
            Command::Cut => 200,
            Command::Copy => 201,
            Command::Paste => 202,
            Command::PasteClean => 204,
            Command::SelectAll => 205,
            Command::FormatFont => 300,
            Command::ViewLineNumbers => 400,
            Command::About => 500,
        }
    }

    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            100 => Some(Command::FileNew),
            101 => Some(Command::FileOpen),
            102 => Some(Command::FileSave),
            103 => Some(Command::FileSaveAs),
            104 => Some(Command::Exit),
            198 => Some(Command::Undo),
            199 => Some(Command::Redo),
            200 => Some(Command::Cut),
            201 => Some(Command::Copy),
            202 => Some(Command::Paste),
            204 => Some(Command::PasteClean),
            205 => Some(Command::SelectAll),
            300 => Some(Command::FormatFont),
            400 => Some(Command::ViewLineNumbers),
            500 => Some(Command::About),
            _ => None,
        }
    }

    /// Every command, for the floor to build its accelerator table.
    pub const ALL: &'static [Command] = &[
        Command::FileNew,
        Command::FileOpen,
        Command::FileSave,
        Command::FileSaveAs,
        Command::Exit,
        Command::Undo,
        Command::Redo,
        Command::Cut,
        Command::Copy,
        Command::Paste,
        Command::PasteClean,
        Command::SelectAll,
        Command::FormatFont,
        Command::ViewLineNumbers,
        Command::About,
    ];

    /// The keyboard shortcut as (ASCII key, Ctrl, Shift), if the command has one.
    pub const fn accel(self) -> Option<(char, bool, bool)> {
        match self {
            // Notepad's own, and every Windows editor's: Ctrl+S saves,
            // Ctrl+Shift+S saves under another name. Same key, the shift
            // the difference - which is why they are written together.
            Command::FileSave => Some(('S', true, false)),
            Command::FileSaveAs => Some(('S', true, true)),
            Command::Undo => Some(('Z', true, false)),
            Command::Redo => Some(('Y', true, false)),
            Command::Cut => Some(('X', true, false)),
            Command::Copy => Some(('C', true, false)),
            Command::Paste => Some(('V', true, false)),
            Command::PasteClean => Some(('V', true, true)),
            Command::SelectAll => Some(('A', true, false)),
            _ => None,
        }
    }
}

// The menu as data; `command: None` is a separator.
pub struct MenuItem {
    pub label: &'static str,
    pub command: Option<Command>,
}

pub struct Menu {
    pub label: &'static str,
    pub items: &'static [MenuItem],
}

pub const MENU: &[Menu] = &[
    Menu {
        label: "&File",
        items: &[
            MenuItem {
                label: "&New",
                command: Some(Command::FileNew),
            },
            MenuItem {
                label: "&Open",
                command: Some(Command::FileOpen),
            },
            MenuItem {
                label: "&Save",
                command: Some(Command::FileSave),
            },
            MenuItem {
                // The ellipsis is the Windows convention: the command
                // asks for more input before it does anything.
                label: "Save &As...",
                command: Some(Command::FileSaveAs),
            },
            MenuItem {
                label: "",
                command: None,
            },
            MenuItem {
                label: "E&xit",
                command: Some(Command::Exit),
            },
        ],
    },
    Menu {
        label: "&Edit",
        items: &[
            MenuItem {
                label: "&Undo",
                command: Some(Command::Undo),
            },
            MenuItem {
                label: "&Redo",
                command: Some(Command::Redo),
            },
            MenuItem {
                label: "",
                command: None,
            },
            MenuItem {
                label: "Cu&t",
                command: Some(Command::Cut),
            },
            MenuItem {
                label: "&Copy",
                command: Some(Command::Copy),
            },
            MenuItem {
                label: "&Paste",
                command: Some(Command::Paste),
            },
            MenuItem {
                label: "Paste Cle&an",
                command: Some(Command::PasteClean),
            },
            MenuItem {
                label: "",
                command: None,
            },
            MenuItem {
                label: "Select &All",
                command: Some(Command::SelectAll),
            },
        ],
    },
    Menu {
        label: "F&ormat",
        items: &[MenuItem {
            label: "&Font...",
            command: Some(Command::FormatFont),
        }],
    },
    Menu {
        label: "&View",
        items: &[MenuItem {
            label: "&Line Numbers",
            command: Some(Command::ViewLineNumbers),
        }],
    },
    Menu {
        label: "&Help",
        items: &[MenuItem {
            label: "&About",
            command: Some(Command::About),
        }],
    },
];

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn command_ids_round_trip() {
        for c in [
            Command::FileNew,
            Command::FileOpen,
            Command::FileSave,
            Command::FileSaveAs,
            Command::Exit,
            Command::About,
        ] {
            assert_eq!(Command::from_id(c.id()), Some(c));
        }
        assert_eq!(Command::from_id(999), None);
    }

    #[test]
    fn clipboard_commands_have_ids_and_shortcuts() {
        assert_eq!(Command::Cut.id(), 200);
        assert_eq!(Command::Copy.id(), 201);
        assert_eq!(Command::Paste.id(), 202);
        assert_eq!(Command::SelectAll.id(), 205);
        assert_eq!(Command::from_id(202), Some(Command::Paste));
        assert_eq!(Command::Paste.accel(), Some(('V', true, false)));
        assert_eq!(Command::Cut.accel(), Some(('X', true, false)));
        assert_eq!(Command::Copy.accel(), Some(('C', true, false)));
        assert_eq!(Command::SelectAll.accel(), Some(('A', true, false)));
        assert_eq!(Command::FileSave.accel(), Some(('S', true, false)));
        assert_eq!(Command::About.accel(), None);
        // Save As has its shortcut: Notepad's own, and the one every
        // Windows editor shares.
        assert_eq!(Command::FileSaveAs.id(), 103);
        assert_eq!(Command::FileSaveAs.accel(), Some(('S', true, true)));
        assert_eq!(Command::from_id(103), Some(Command::FileSaveAs));
    }

    #[test]
    fn menu_tree_shape() {
        // File first, Help last, separators carry no command.
        assert_eq!(MENU[0].label, "&File");
        assert_eq!(MENU.last().unwrap().label, "&Help");
        assert!(MENU[0].items.iter().any(|i| i.command.is_none()));
    }

    /// Save As is its own row, directly under Save - a user looking for
    /// it finds it where every Windows editor puts it. And it is a
    /// DIFFERENT command from Save: same dialog, different promise.
    #[test]
    fn save_as_is_its_own_menu_row_under_save() {
        let file: Vec<Option<Command>> = MENU[0].items.iter().map(|i| i.command).collect();
        let save = file
            .iter()
            .position(|c| *c == Some(Command::FileSave))
            .expect("File > Save");
        assert_eq!(
            file.get(save + 1),
            Some(&Some(Command::FileSaveAs)),
            "the row under Save must be Save As"
        );
        let row = &MENU[0].items[save + 1];
        assert!(
            row.label.contains("Save") && row.label.to_lowercase().contains("as"),
            "label reads {:?}",
            row.label
        );
        assert_ne!(Command::FileSave.id(), Command::FileSaveAs.id());
    }

    /// Every shortcut, spelled as the INTENT - not derived from the
    /// same data the floor builds the menu from. (The e2e scenario
    /// compares the window's hint against `accel()`, so a wrong
    /// `accel()` moves both sides together and passes: proven by a
    /// sabotage that took Shift off Paste Clean and went green.) The
    /// truth is written here, as literals, and `accel()` is checked
    /// against it.
    #[test]
    fn shortcuts_are_the_intended_keys() {
        let intended: &[(Command, (char, bool, bool))] = &[
            (Command::FileSave, ('S', true, false)),
            (Command::FileSaveAs, ('S', true, true)),
            (Command::Undo, ('Z', true, false)),
            (Command::Redo, ('Y', true, false)),
            (Command::Cut, ('X', true, false)),
            (Command::Copy, ('C', true, false)),
            (Command::Paste, ('V', true, false)),
            (Command::PasteClean, ('V', true, true)),
            (Command::SelectAll, ('A', true, false)),
        ];
        for (command, keys) in intended {
            assert_eq!(command.accel(), Some(*keys), "{command:?}");
        }
        // And nothing else has one: a shortcut that appears without
        // being intended is a collision waiting for a key.
        for command in Command::ALL {
            if !intended.iter().any(|(c, _)| *c == *command) {
                assert_eq!(
                    command.accel(),
                    None,
                    "{command:?} has a shortcut nobody intended"
                );
            }
        }
    }

    /// Ids ascend with menu position, within every menu - so Exit is
    /// the last File id, and a row inserted "where there was a gap"
    /// cannot hide. (Save As once took 104 because Exit had 103, and
    /// the File menu read 100, 101, 102, 104, 103.) The numbers
    /// themselves are contract, not meaning; their ORDER is what a
    /// reader expects.
    #[test]
    fn ids_ascending_in_menu_order() {
        for top in MENU {
            let mut last = 0u32;
            for item in top.items {
                if let Some(command) = item.command {
                    assert!(
                        command.id() > last,
                        "{}: {} has id {} after {}",
                        top.label,
                        item.label,
                        command.id(),
                        last
                    );
                    last = command.id();
                }
            }
        }
    }

    /// The accelerator table is built from this metadata; these ids and
    /// keys must stay in step with the menu.
    #[test]
    fn every_command_round_trips_through_its_id() {
        for command in Command::ALL {
            assert_eq!(Command::from_id(command.id()), Some(*command));
        }
    }

    #[test]
    fn paste_clean_is_ctrl_shift_v() {
        assert_eq!(Command::PasteClean.accel(), Some(('V', true, true)));
        assert_eq!(Command::PasteClean.id(), 204);
        assert_eq!(Command::SelectAll.id(), 205);
    }

    /// tools/smoke.ps1 posts WM_COMMAND with these numbers, taken from its
    /// own `$Ids` table. This is the one place the two are held together:
    /// when a command is added or renumbered, change both, and this test
    /// names the table that drifted.
    #[test]
    fn smoke_ids_match_command_ids() {
        let smoke_table: &[(Command, u32)] = &[
            (Command::FileNew, 100),
            (Command::FileOpen, 101),
            (Command::FileSave, 102),
            (Command::FileSaveAs, 103),
            (Command::Exit, 104),
            (Command::Undo, 198),
            (Command::Redo, 199),
            (Command::Cut, 200),
            (Command::Copy, 201),
            (Command::Paste, 202),
            (Command::PasteClean, 204),
            (Command::SelectAll, 205),
            (Command::FormatFont, 300),
            (Command::ViewLineNumbers, 400),
            (Command::About, 500),
        ];
        for (command, id) in smoke_table {
            assert_eq!(
                command.id(),
                *id,
                "tools/smoke.ps1 $Ids drifted for {command:?}"
            );
        }
        // Every command is in the table, so a new one cannot be forgotten.
        assert_eq!(
            smoke_table.len(),
            Command::ALL.len(),
            "a command is missing from the smoke $Ids table"
        );
    }
}
