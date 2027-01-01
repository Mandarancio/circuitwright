//! Everything the window can be told to do, by menu, key or name.

use eframe::egui::{Key, KeyboardShortcut, Modifiers};

use crate::layout::View;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// The dialog with the latest projects.
    Projects,
    ImportKicad,
    NewFile,
    /// The list of the project's files.
    OpenFile,
    /// The list of the files that were in the editor, the latest first.
    SwitchFile,
    Save,
    SaveAll,
    Quit,
    Simulate,
    /// Runs the firmware on the circuit, or stops it.
    RunLive,
    /// Builds the firmware from its source.
    BuildFirmware,
    /// How fast the designs of the FPGAs are.
    CheckTiming,
    /// The same, and runs it then.
    BuildAndRun,
    /// The files other tools read, as `circuitwright-cli build` writes them.
    Build,
    ExportKicad,
    ExportGerbers,
    ExportGlb,
    /// Has KiCad check the design.
    CheckKicad,
    /// The settings of the checks, with the project's KiCad rules.
    CheckSettings,
    /// What can be written at the cursor.
    Complete,
    GoToDefinition,
    FindUses,
    Rename,
    Format,
    /// The dialog that makes a part.
    NewPart,
    /// The dialog that brings parts from files or the net.
    ImportParts,
    /// Has the linter's rules made out of a data sheet or a good design.
    SuggestRules,
    DraftModel,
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
    Settings,
    /// The guides that set up the other programs.
    SetUp,
}

impl Command {
    /// The commands of the palette, in its order.
    pub fn all() -> Vec<Command> {
        use Command::*;
        let mut all = vec![Simulate, RunLive, BuildFirmware, BuildAndRun, CheckTiming, Build, Projects, ImportKicad, OpenFile, SwitchFile, Save, SaveAll, NewFile];
        all.extend([ExportKicad, ExportGerbers, ExportGlb, CheckKicad, CheckSettings]);
        all.extend([GoToDefinition, FindUses, Rename, Format, Complete]);
        all.extend([NewPart, ImportParts, SuggestRules, DraftModel]);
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
            Settings,
            SetUp,
            Quit,
        ]);
        all
    }

    /// Every command that can have a key.
    pub fn keyed() -> Vec<Command> {
        let mut all = vec![Command::Palette];
        all.extend(Self::all());
        all
    }

    /// The name of the command in the settings: that of the variant, such as
    /// `save-all`, or `show-pcb`.
    pub fn id(self) -> String {
        if let Command::Show(view) = self {
            // It was called that once, and may be in the user's settings.
            if view == View::Plots {
                return "show-plots".into();
            }
            return format!("show-{}", view.name().to_lowercase().replace(' ', "-"));
        }
        let mut id = String::new();
        for letter in format!("{self:?}").chars() {
            if letter.is_uppercase() && !id.is_empty() {
                id.push('-');
            }
            id.extend(letter.to_lowercase());
        }
        id
    }

    pub fn label(self) -> String {
        match self {
            Command::Projects => "Open or create a project…".into(),
            Command::ImportKicad => "Import a KiCad project…".into(),
            Command::NewFile => "New file…".into(),
            Command::OpenFile => "Open a file…".into(),
            Command::SwitchFile => "Switch to a recent file…".into(),
            Command::Save => "Save".into(),
            Command::SaveAll => "Save all".into(),
            Command::Quit => "Quit".into(),
            Command::Simulate => "Run simulation and tests".into(),
            Command::RunLive => "Run the firmware live, or stop it".into(),
            Command::BuildFirmware => "Build the firmware".into(),
            Command::CheckTiming => "Check the timing of the FPGA".into(),
            Command::BuildAndRun => "Build the firmware and run it live".into(),
            Command::Build => "Build KiCad files, netlist and parts list".into(),
            Command::ExportKicad => "Export as KiCad project".into(),
            Command::ExportGerbers => "Export Gerbers".into(),
            Command::ExportGlb => "Export 3D model (.glb)".into(),
            Command::CheckKicad => "Check with KiCad".into(),
            Command::CheckSettings => "Checks and KiCad rules…".into(),
            Command::Complete => "Complete the word".into(),
            Command::GoToDefinition => "Go to definition".into(),
            Command::FindUses => "Find uses".into(),
            Command::Rename => "Rename…".into(),
            Command::Format => "Format the code".into(),
            Command::NewPart => "New part…".into(),
            Command::ImportParts => "Import parts…".into(),
            Command::DraftModel => "Model of a chip from its data sheet…".into(),
            Command::SuggestRules => "Rules from a data sheet or reference design…".into(),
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
            Command::Settings => "Settings…".into(),
            Command::SetUp => "Set up tools…".into(),
        }
    }

    /// The usual key. The one in force is in [`super::keys::Keys`].
    pub fn shortcut(self) -> Option<KeyboardShortcut> {
        const CTRL: Modifiers = Modifiers::COMMAND;
        const CTRL_SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        let (modifiers, key) = match self {
            Command::Projects => (CTRL, Key::O),
            Command::NewFile => (CTRL, Key::N),
            Command::OpenFile => (CTRL, Key::E),
            Command::SwitchFile => (CTRL_SHIFT, Key::E),
            Command::Save => (CTRL, Key::S),
            Command::SaveAll => (CTRL_SHIFT, Key::S),
            Command::Quit => (CTRL, Key::Q),
            Command::Simulate => (Modifiers::NONE, Key::F5),
            Command::RunLive => (Modifiers::SHIFT, Key::F5),
            Command::BuildAndRun => (CTRL, Key::F5),
            Command::BuildFirmware => (CTRL_SHIFT, Key::B),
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
            Command::Settings => (CTRL, Key::Comma),
            Command::Build => (CTRL, Key::B),
            Command::Show(View::Parts) => (CTRL, Key::P),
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
                | Command::RunLive
                | Command::BuildAndRun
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
        let all = Command::keyed();
        let keys: Vec<_> = all.iter().filter_map(|command| command.shortcut()).collect();
        for (i, key) in keys.iter().enumerate() {
            assert!(!keys[i + 1..].contains(key), "{key:?}");
        }
    }
}
