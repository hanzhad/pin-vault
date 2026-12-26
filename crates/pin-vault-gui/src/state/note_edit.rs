use zeroize::{Zeroize, Zeroizing};

use super::forms::{FieldPatch, UpdateEntryForm};

/// Inline edit lifecycle for an encrypted secret note in `UpdateEntryForm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoteEditState {
    #[default]
    Locked,
    Unlocking,
    Unlocked,
    MarkedClear,
}

impl UpdateEntryForm {
    fn reset_note_unlock_fields(&mut self) {
        self.note_unlock_pin.zeroize();
        self.note_unlock_pin_revealed = false;
        self.note_unlock_error = None;
    }

    pub fn begin_note_unlock(&mut self) {
        self.reset_note_unlock_fields();
        self.note_state = NoteEditState::Unlocking;
    }

    pub fn cancel_note_unlock(&mut self) {
        self.reset_note_unlock_fields();
        self.note_state = NoteEditState::Locked;
    }

    pub fn complete_note_unlock(&mut self, note: Zeroizing<String>) {
        self.reset_note_unlock_fields();
        self.note_original = Some(note.clone());
        self.note = note;
        self.note_state = NoteEditState::Unlocked;
        self.note_patch = FieldPatch::Keep;
        self.replace_note = false;
        self.field_errors.note = None;
    }

    pub fn fail_note_unlock(&mut self, err: String) {
        self.note_unlock_pin.zeroize();
        self.note_unlock_pin_revealed = false;
        self.note_unlock_error = Some(err);
        self.note_state = NoteEditState::Unlocking;
    }

    pub fn lock_note(&mut self) {
        self.note.zeroize();
        if let Some(ref mut orig) = self.note_original { orig.zeroize(); }
        self.note_original = None;
        self.reset_note_unlock_fields();
        self.note_state = NoteEditState::Locked;
        self.note_patch = FieldPatch::Keep;
        self.replace_note = false;
        self.field_errors.note = None;
    }

    pub fn mark_note_clear(&mut self) {
        if self.is_note_entry { return; }
        self.reset_note_unlock_fields();
        self.note_state = NoteEditState::MarkedClear;
        self.note_patch = FieldPatch::Clear;
        self.replace_note = false;
        self.field_errors.note = None;
    }

    pub fn undo_note_clear(&mut self) {
        self.note_state = if self.note_original.is_some() { NoteEditState::Unlocked } else { NoteEditState::Locked };
        self.note_patch = FieldPatch::Keep;
        self.replace_note = false;
    }

    pub fn resolved_note_patch(&self) -> FieldPatch<Zeroizing<String>> {
        match self.note_state {
            NoteEditState::MarkedClear => FieldPatch::Clear,
            NoteEditState::Unlocked => {
                if self.is_note_entry && self.note.trim().is_empty() {
                    return FieldPatch::Set(self.note.clone());
                }
                let unchanged = self.note_original.as_ref().is_some_and(|o| o.as_str() == self.note.as_str());
                if unchanged && !self.replace_note && matches!(self.note_patch, FieldPatch::Keep) {
                    FieldPatch::Keep
                } else {
                    FieldPatch::Set(self.note.clone())
                }
            }
            NoteEditState::Locked | NoteEditState::Unlocking => match &self.note_patch {
                FieldPatch::Clear => FieldPatch::Clear,
                FieldPatch::Set(_) => FieldPatch::Set(self.note.clone()),
                FieldPatch::Keep if self.replace_note => FieldPatch::Set(self.note.clone()),
                FieldPatch::Keep => FieldPatch::Keep,
            },
        }
    }
}
