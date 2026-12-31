use super::*;
use crate::doc::Edit;

#[derive(Default)]
pub(super) struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

#[derive(Clone, Copy)]
pub(super) enum Step {
    New,
    Undo,
    Redo,
}

impl App {
    pub(super) fn written(&mut self, edit: Option<Edit>, step: Step) -> io::Result<()> {
        let id = self.id();
        let Some(edit) = edit else {
            self.reload(id)?;
            return Ok(());
        };
        if let Some(r) = &mut self.remote {
            r.session.capture(&self.docs[&id].path)?;
        }
        let old = self.doc().text.clone();
        let mut history = self.histories.remove(&id).unwrap_or_default();
        self.reload(id)?;
        // A writer can race the save or have its edits rebased into an editor write.
        // Only retain byte offsets when the whole transition matches.
        if !edit.matches(&old, &self.doc().text) {
            return Ok(());
        }
        if matches!(step, Step::New) {
            history.redo.clear();
        }
        let index = self.doc().blocks.at_or_after(edit.after);
        match step {
            Step::Undo => history.redo.push(edit.inverse()),
            Step::New | Step::Redo => history.undo.push(edit.inverse()),
        }
        self.histories.insert(id, history);
        if !self.editing() {
            self.page_mut().reader.focus(index);
        }
        Ok(())
    }

    pub(super) fn block_key(&mut self, key: char) -> io::Result<()> {
        let id = self.id();
        let blocks = self.page().reader.selected();
        let doc = &self.docs[&id];
        if key != 'y' {
            self.editable(&doc.path)?;
        }
        let (edit, step) = match key {
            'y' | 'd' => {
                let text = doc.selection_text(&blocks);
                if text.is_empty() {
                    return Ok(());
                }
                if key == 'y' {
                    self.page_mut().reader.focus(blocks.start);
                    self.copy(&text);
                    self.block_register = Some(text);
                    return Ok(());
                }
                let edit = doc.delete_blocks(blocks);
                edit.write_to(doc)?;
                self.block_register = Some(text);
                (edit, Step::New)
            }
            'p' => {
                let Some(text) = &self.block_register else {
                    self.notice = "No block copied · y to copy".into();
                    return Ok(());
                };
                let edit = doc.paste_block(blocks.end - 1, text);
                edit.write_to(doc)?;
                (edit, Step::New)
            }
            'u' | 'r' => {
                let history = self.histories.entry(id).or_default();
                let (stack, step) = if key == 'u' {
                    (&mut history.undo, Step::Undo)
                } else {
                    (&mut history.redo, Step::Redo)
                };
                let Some(edit) = stack.last() else {
                    self.notice = if key == 'u' {
                        "Nothing to undo"
                    } else {
                        "Nothing to redo"
                    }
                    .into();
                    return Ok(());
                };
                edit.write(&doc.path, &doc.text)?;
                (stack.pop().unwrap(), step)
            }
            _ => unreachable!(),
        };
        self.page_mut().reader.collapse();
        self.written(Some(edit), step)
    }
}
