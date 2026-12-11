//! What a key or a palette entry can make the shell do.

/// Something the shell does on a key press or from the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Opens the command palette.
    OpenPalette,
    /// Shows the help overlay for the active mode, or hides it.
    ToggleHelp,
    /// Closes the palette or the help overlay.
    Close,
    /// Adds a typed character to the palette query.
    PaletteType(char),
    /// Removes the last character of the palette query.
    PaletteBackspace,
    /// Moves the palette selection down one entry.
    PaletteDown,
    /// Moves the palette selection up one entry.
    PaletteUp,
    /// Runs the selected palette entry.
    PaletteRun,
    /// Lists the project's boards in the status line.
    ShowBoards,
    /// Scrolls the canvas to what lies to the left.
    PanLeft,
    /// Scrolls the canvas to what lies below.
    PanDown,
    /// Scrolls the canvas to what lies above.
    PanUp,
    /// Scrolls the canvas to what lies to the right.
    PanRight,
    /// Zooms the canvas in one step, about its centre.
    ZoomIn,
    /// Zooms the canvas out one step, about its centre.
    ZoomOut,
    /// Shows the whole drawing in the canvas.
    ZoomFit,
    /// Undoes the newest change set.
    Undo,
    /// Redoes the most recently undone change set.
    Redo,
    /// Selects every item on the sheet.
    SelectAll,
    /// Clears the selection.
    ClearSelection,
    /// Starts a box selection at the pointer's sheet position.
    BoxSelectStart,
    /// Ends the box selection under the pointer's sheet position.
    BoxSelectEnd,
    /// Moves the selected items one grid step left, in millimetres.
    NudgeLeft,
    /// Moves the selected items one grid step right, in millimetres.
    NudgeRight,
    /// Moves the selected items one grid step up, in millimetres.
    NudgeUp,
    /// Moves the selected items one grid step down, in millimetres.
    NudgeDown,
    /// Copies the selected items, offset by one grid step.
    Duplicate,
    /// Opens the property editor over the selected symbol.
    EditProperties,
    /// Walks the property editor to the next property.
    PropertyNext,
    /// Walks the property editor to the previous property.
    PropertyPrev,
    /// Edits the value of the property under the cursor.
    PropertyEditValue,
    /// Edits the name of the property under the cursor.
    PropertyEditName,
    /// Commits the property editor's typed text.
    PropertyCommit,
    /// Cancels the property editor's typed text.
    PropertyCancel,
    /// Types a character into the property editor's field.
    PropertyType(char),
    /// Deletes the last character of the property editor's field.
    PropertyBackspace,
    /// Deletes the selected items.
    DeleteSelection,
    /// Rotates the selected items a quarter turn about their anchor.
    RotateSelected,
    /// Rotates the selected items a quarter turn the other way.
    RotateSelectedBack,
    /// Mirrors the selected items about the X axis.
    MirrorSelectedX,
    /// Mirrors the selected items about the Y axis.
    MirrorSelectedY,
    /// Starts a wire at the pointer's sheet position, snapped to the grid.
    StartWire,
    /// Commits the wire in progress, and starts another from its last point.
    CommitWire,
    /// Commits the wire in progress and leaves wire mode.
    FinishWire,
    /// Cancels the wire in progress without committing it.
    CancelWire,
    /// Moves the free end of the wire in progress to the pointer's sheet
    /// position.
    MoveWireEnd,
    /// Starts placing a local label at the pointer's sheet position.
    StartLocalLabel,
    /// Starts placing a global label at the pointer's sheet position.
    StartGlobalLabel,
    /// Starts placing a power label at the pointer's sheet position.
    StartPowerLabel,
    /// Commits the label in progress, typed inline.
    CommitLabel,
    /// Cancels the label in progress without committing it.
    CancelLabel,
    /// Types a character into the label being placed.
    LabelType(char),
    /// Removes the last character of the label being placed.
    LabelBackspace,
    /// Opens the symbol chooser over the sheet, so a symbol can be placed.
    ChooseSymbol,
    /// Places the symbol the chooser highlights, snapped to the grid.
    PlaceSymbol,
    /// Restores the newest autosave over the sheet in memory.
    Recover,
    /// Drops the offered autosave, keeping what is on disk.
    DiscardRecovery,
    /// Closes the application.
    Quit,
}

impl Action {
    /// Every action a key can be bound to, in the order the keymap names them.
    ///
    /// [`Action::PaletteType`] is not among them: it carries the typed
    /// character, which the palette takes as it is typed.
    pub const BINDABLE: &[Action] = &[
        Action::OpenPalette,
        Action::ToggleHelp,
        Action::Close,
        Action::PaletteBackspace,
        Action::PaletteDown,
        Action::PaletteUp,
        Action::PaletteRun,
        Action::ShowBoards,
        Action::PanLeft,
        Action::PanDown,
        Action::PanUp,
        Action::PanRight,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomFit,
        Action::Undo,
        Action::Redo,
        Action::SelectAll,
        Action::ClearSelection,
        Action::BoxSelectStart,
        Action::BoxSelectEnd,
        Action::NudgeLeft,
        Action::NudgeRight,
        Action::NudgeUp,
        Action::NudgeDown,
        Action::Duplicate,
        Action::EditProperties,
        Action::PropertyNext,
        Action::PropertyPrev,
        Action::PropertyEditValue,
        Action::PropertyEditName,
        Action::DeleteSelection,
        Action::RotateSelected,
        Action::RotateSelectedBack,
        Action::MirrorSelectedX,
        Action::MirrorSelectedY,
        Action::StartWire,
        Action::CommitWire,
        Action::FinishWire,
        Action::CancelWire,
        Action::MoveWireEnd,
        Action::StartLocalLabel,
        Action::StartGlobalLabel,
        Action::StartPowerLabel,
        Action::CommitLabel,
        Action::CancelLabel,
        Action::ChooseSymbol,
        Action::PlaceSymbol,
        Action::Recover,
        Action::DiscardRecovery,
        Action::Quit,
    ];

    /// A short, stable identifier, as the keymap file spells it.
    pub fn id(&self) -> &'static str {
        match self {
            Self::OpenPalette => "palette.open",
            Self::ToggleHelp => "help.toggle",
            Self::Close => "close",
            Self::PaletteType(_) => "palette.type",
            Self::PaletteBackspace => "palette.backspace",
            Self::PaletteDown => "palette.down",
            Self::PaletteUp => "palette.up",
            Self::PaletteRun => "palette.run",
            Self::ShowBoards => "project.show_boards",
            Self::PanLeft => "canvas.pan_left",
            Self::PanDown => "canvas.pan_down",
            Self::PanUp => "canvas.pan_up",
            Self::PanRight => "canvas.pan_right",
            Self::ZoomIn => "canvas.zoom_in",
            Self::ZoomOut => "canvas.zoom_out",
            Self::ZoomFit => "canvas.zoom_fit",
            Self::Undo => "edit.undo",
            Self::Redo => "edit.redo",
            Self::SelectAll => "select.all",
            Self::ClearSelection => "select.clear",
            Self::BoxSelectStart => "select.box_start",
            Self::BoxSelectEnd => "select.box_end",
            Self::NudgeLeft => "edit.nudge_left",
            Self::NudgeRight => "edit.nudge_right",
            Self::NudgeUp => "edit.nudge_up",
            Self::NudgeDown => "edit.nudge_down",
            Self::Duplicate => "edit.duplicate",
            Self::EditProperties => "edit.properties",
            Self::PropertyNext => "property.next",
            Self::PropertyPrev => "property.prev",
            Self::PropertyEditValue => "property.edit_value",
            Self::PropertyEditName => "property.edit_name",
            Self::PropertyCommit => "property.commit",
            Self::PropertyCancel => "property.cancel",
            Self::PropertyType(_) => "property.type",
            Self::PropertyBackspace => "property.backspace",
            Self::DeleteSelection => "edit.delete_selection",
            Self::RotateSelected => "edit.rotate_selected",
            Self::RotateSelectedBack => "edit.rotate_selected_back",
            Self::MirrorSelectedX => "edit.mirror_selected_x",
            Self::MirrorSelectedY => "edit.mirror_selected_y",
            Self::StartWire => "wire.start",
            Self::CommitWire => "wire.commit",
            Self::FinishWire => "wire.finish",
            Self::CancelWire => "wire.cancel",
            Self::MoveWireEnd => "wire.move_end",
            Self::StartLocalLabel => "label.local",
            Self::StartGlobalLabel => "label.global",
            Self::StartPowerLabel => "label.power",
            Self::CommitLabel => "label.commit",
            Self::CancelLabel => "label.cancel",
            Self::LabelType(_) => "label.type",
            Self::LabelBackspace => "label.backspace",
            Self::ChooseSymbol => "symbol.choose",
            Self::PlaceSymbol => "symbol.place",
            Self::Recover => "autosave.recover",
            Self::DiscardRecovery => "autosave.discard",
            Self::Quit => "app.quit",
        }
    }

    /// The action an identifier from a keymap file names, if it is one a key
    /// can be bound to.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::BINDABLE
            .iter()
            .copied()
            .find(|action| action.id() == id)
    }

    /// What the action does, shown in the help overlay.
    pub fn description(&self) -> &'static str {
        match self {
            Self::OpenPalette => "command palette",
            Self::ToggleHelp => "help for this mode",
            Self::Close => "close",
            Self::PaletteType(_) => "type a character",
            Self::PaletteBackspace => "delete a character",
            Self::PaletteDown => "next entry",
            Self::PaletteUp => "previous entry",
            Self::PaletteRun => "run the entry",
            Self::ShowBoards => "list the project's boards",
            Self::PanLeft => "pan left",
            Self::PanDown => "pan down",
            Self::PanUp => "pan up",
            Self::PanRight => "pan right",
            Self::ZoomIn => "zoom in",
            Self::ZoomOut => "zoom out",
            Self::ZoomFit => "fit the drawing in the canvas",
            Self::Undo => "undo the last edit",
            Self::Redo => "redo the last undone edit",
            Self::SelectAll => "select every item",
            Self::ClearSelection => "clear the selection",
            Self::BoxSelectStart => "start a box selection",
            Self::BoxSelectEnd => "end a box selection",
            Self::NudgeLeft => "move the selection one step left",
            Self::NudgeRight => "move the selection one step right",
            Self::NudgeUp => "move the selection one step up",
            Self::NudgeDown => "move the selection one step down",
            Self::Duplicate => "copy the selection",
            Self::EditProperties => "edit the properties of the selection",
            Self::PropertyNext => "next property",
            Self::PropertyPrev => "previous property",
            Self::PropertyEditValue => "edit the property's value",
            Self::PropertyEditName => "edit the property's name",
            Self::PropertyCommit => "commit the property editor",
            Self::PropertyType(_) => "type a character",
            Self::PropertyBackspace => "delete a character",
            Self::PropertyCancel => "cancel the property editor",
            Self::DeleteSelection => "delete the selection",
            Self::RotateSelected => "rotate the selection",
            Self::RotateSelectedBack => "rotate the selection back",
            Self::MirrorSelectedX => "mirror the selection about X",
            Self::MirrorSelectedY => "mirror the selection about Y",
            Self::StartWire => "start a wire",
            Self::CommitWire => "commit the wire and keep drawing",
            Self::FinishWire => "commit the wire and finish",
            Self::CancelWire => "cancel the wire in progress",
            Self::MoveWireEnd => "move the free end of the wire",
            Self::StartLocalLabel => "start a local label",
            Self::StartGlobalLabel => "start a global label",
            Self::StartPowerLabel => "start a power label",
            Self::CommitLabel => "commit the label",
            Self::CancelLabel => "cancel the label",
            Self::LabelType(_) => "type a character",
            Self::LabelBackspace => "delete a character",
            Self::ChooseSymbol => "choose a symbol to place",
            Self::PlaceSymbol => "place the chosen symbol",
            Self::Recover => "restore the newest autosave",
            Self::DiscardRecovery => "drop the offered autosave",
            Self::Quit => "quit",
        }
    }

    /// The entries the palette offers, in their default order.
    pub fn palette_entries() -> &'static [(Action, &'static str, &'static str)] {
        &[
            (Action::ShowBoards, "Boards", "list the project's boards"),
            (
                Action::ToggleHelp,
                "Help",
                "show the keys of the active mode",
            ),
            (Action::Undo, "Undo", "undo the last edit"),
            (Action::Redo, "Redo", "redo the last undone edit"),
            (Action::SelectAll, "Select all", "select every item"),
            (
                Action::EditProperties,
                "Properties",
                "edit the properties of the selection",
            ),
            (
                Action::Recover,
                "Recover autosave",
                "restore the newest autosave",
            ),
            (
                Action::DiscardRecovery,
                "Discard autosave",
                "keep the sheet on disk",
            ),
            (Action::Quit, "Quit", "close the application"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_ids_are_unique() {
        let all = [
            Action::OpenPalette,
            Action::ToggleHelp,
            Action::Close,
            Action::PaletteType('x'),
            Action::PaletteBackspace,
            Action::PaletteDown,
            Action::PaletteUp,
            Action::PaletteRun,
            Action::ShowBoards,
            Action::PanLeft,
            Action::PanDown,
            Action::PanUp,
            Action::PanRight,
            Action::ZoomIn,
            Action::ZoomOut,
            Action::ZoomFit,
            Action::Quit,
            Action::NudgeLeft,
            Action::NudgeRight,
            Action::NudgeUp,
            Action::NudgeDown,
            Action::Duplicate,
            Action::DeleteSelection,
            Action::RotateSelected,
            Action::RotateSelectedBack,
            Action::MirrorSelectedX,
            Action::MirrorSelectedY,
            Action::EditProperties,
            Action::PropertyNext,
            Action::PropertyPrev,
            Action::PropertyEditValue,
            Action::PropertyEditName,
            Action::PropertyCommit,
            Action::PropertyCancel,
            Action::StartWire,
            Action::CommitWire,
            Action::FinishWire,
            Action::CancelWire,
            Action::MoveWireEnd,
            Action::ChooseSymbol,
            Action::PlaceSymbol,
            Action::SelectAll,
            Action::ClearSelection,
            Action::BoxSelectStart,
            Action::BoxSelectEnd,
            Action::Recover,
            Action::DiscardRecovery,
        ];
        let mut ids: Vec<&str> = all.iter().map(Action::id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
    }

    #[test]
    fn identifiers_resolve_back_to_their_bindable_action() {
        for action in Action::BINDABLE {
            assert_eq!(
                Action::from_id(action.id()),
                Some(*action),
                "{}",
                action.id()
            );
        }
        assert_eq!(Action::from_id("palette.type"), None);
        assert_eq!(Action::from_id("app.quit "), None);
        assert_eq!(Action::from_id("no.such_action"), None);
    }

    #[test]
    fn every_palette_entry_is_bindable() {
        for (action, _, _) in Action::palette_entries() {
            assert!(Action::BINDABLE.contains(action), "{}", action.id());
        }
    }
}
