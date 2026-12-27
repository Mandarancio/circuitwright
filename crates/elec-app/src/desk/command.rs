//! Everything the window can be told to do, by menu, key or name.

use eframe::egui::{Key, KeyboardShortcut, Modifiers};

use crate::layout::View;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// The dialog with the latest projects.
    Projects,
    NewFile,
    Save,
    SaveAll,
    Quit,
    Simulate,
    ExportGerbers,
    ExportGlb,
    /// What can be written at the cursor.
    Complete,
    GoToDefinition,
    FindUses,
    Rename,
    Format,
    Show(View),
    Fit,
    SplitRight,
    SplitDown,
    Maximize,
    CloseArea,
    NextWorkspace,
    PreviousWorkspace,
    DuplicateWorkspace,
    KeepLayout,
    RestoreLayout,
    FactoryLayout,
    Palette,
}

impl Command {
    /// The commands of the palette, in its order.
    pub fn all() -> Vec<Command> {
        use Command::*;
        let mut all = vec![Simulate, Projects, Save, SaveAll, NewFile, ExportGerbers, ExportGlb];
        all.extend([GoToDefinition, FindUses, Rename, Format, Complete]);
        all.extend(View::ALL.map(Show));
        all.extend([
            Fit,
            Maximize,
            SplitRight,
            SplitDown,
            CloseArea,
            NextWorkspace,
            PreviousWorkspace,
            DuplicateWorkspace,
            KeepLayout,
            RestoreLayout,
            FactoryLayout,
            Quit,
        ]);
        all
    }

    pub fn label(self) -> String {
        match self {
            Command::Projects => "Open or create a project…".into(),
            Command::NewFile => "New file…".into(),
            Command::Save => "Save".into(),
            Command::SaveAll => "Save all".into(),
            Command::Quit => "Quit".into(),
            Command::Simulate => "Run simulation and tests".into(),
            Command::ExportGerbers => "Export Gerbers".into(),
            Command::ExportGlb => "Export 3D model (.glb)".into(),
            Command::Complete => "Complete the word".into(),
            Command::GoToDefinition => "Go to definition".into(),
            Command::FindUses => "Find uses".into(),
            Command::Rename => "Rename…".into(),
            Command::Format => "Format the code".into(),
            Command::Show(view) => format!("Show {}", view.name()),
            Command::Fit => "Fit view".into(),
            Command::SplitRight => "Split area right".into(),
            Command::SplitDown => "Split area down".into(),
            Command::Maximize => "Maximize or restore area".into(),
            Command::CloseArea => "Close area".into(),
            Command::NextWorkspace => "Next workspace".into(),
            Command::PreviousWorkspace => "Previous workspace".into(),
            Command::DuplicateWorkspace => "Duplicate workspace".into(),
            Command::KeepLayout => "Save layout as my default".into(),
            Command::RestoreLayout => "Reset layout to my default".into(),
            Command::FactoryLayout => "Reset layout to factory default".into(),
            Command::Palette => "Find a command".into(),
        }
    }

    pub fn shortcut(self) -> Option<KeyboardShortcut> {
        const CTRL: Modifiers = Modifiers::COMMAND;
        const CTRL_SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        let (modifiers, key) = match self {
            Command::Projects => (CTRL, Key::O),
            Command::NewFile => (CTRL, Key::N),
            Command::Save => (CTRL, Key::S),
            Command::SaveAll => (CTRL_SHIFT, Key::S),
            Command::Quit => (CTRL, Key::Q),
            Command::Simulate => (Modifiers::NONE, Key::F5),
            Command::Complete => (CTRL, Key::Period),
            Command::GoToDefinition => (Modifiers::NONE, Key::F12),
            Command::FindUses => (Modifiers::SHIFT, Key::F12),
            Command::Rename => (Modifiers::NONE, Key::F2),
            Command::Format => (CTRL_SHIFT, Key::I),
            Command::Fit => (CTRL_SHIFT, Key::F),
            Command::SplitRight => (CTRL, Key::Backslash),
            Command::SplitDown => (CTRL_SHIFT, Key::Backslash),
            Command::Maximize => (CTRL, Key::Space),
            Command::CloseArea => (CTRL, Key::W),
            Command::NextWorkspace => (CTRL, Key::PageDown),
            Command::PreviousWorkspace => (CTRL, Key::PageUp),
            Command::Palette => (CTRL, Key::K),
            Command::Show(View::Assistant) => (CTRL, Key::I),
            _ => return None,
        };
        Some(KeyboardShortcut::new(modifiers, key))
    }

    /// Whether the key works while the KiCad sheet has the keyboard, whose
    /// own keys take most of the others.
    pub fn works_over_sheet(self) -> bool {
        matches!(
            self,
            Command::Simulate
                | Command::Maximize
                | Command::NextWorkspace
                | Command::PreviousWorkspace
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_commands_share_a_key() {
        let mut all = Command::all();
        all.push(Command::Palette);
        let keys: Vec<_> = all.iter().filter_map(|command| command.shortcut()).collect();
        for (i, key) in keys.iter().enumerate() {
            assert!(!keys[i + 1..].contains(key), "{key:?}");
        }
    }
}
