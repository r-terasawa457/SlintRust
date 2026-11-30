//! Generic bounded Undo/Redo stack for optimistic edits, list reordering, and Kanban moves.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRecord<T> {
    pub label: String,
    pub before: T,
    pub after: T,
}

#[derive(Debug, Clone)]
pub struct UndoStack<T> {
    capacity: usize,
    undo_stack: Vec<UndoRecord<T>>,
    redo_stack: Vec<UndoRecord<T>>,
}

impl<T: Clone> UndoStack<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn push(&mut self, label: impl Into<String>, before: T, after: T) {
        self.redo_stack.clear();
        self.undo_stack.push(UndoRecord {
            label: label.into(),
            before,
            after,
        });
        while self.undo_stack.len() > self.capacity {
            self.undo_stack.remove(0);
        }
    }

    pub fn undo(&mut self) -> Option<UndoRecord<T>> {
        let rec = self.undo_stack.pop()?;
        self.redo_stack.push(rec.clone());
        Some(rec)
    }

    pub fn redo(&mut self) -> Option<UndoRecord<T>> {
        let rec = self.redo_stack.pop()?;
        self.undo_stack.push(rec.clone());
        Some(rec)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|r| r.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|r| r.label.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_roundtrip_and_branch_clear() {
        let mut stack = UndoStack::new(2);
        stack.push("step 1", 0, 1);
        stack.push("step 2", 1, 2);
        assert!(stack.can_undo());
        assert_eq!(stack.undo_label(), Some("step 2"));

        let u = stack.undo().unwrap();
        assert_eq!(u.before, 1);
        assert!(stack.can_redo());

        let r = stack.redo().unwrap();
        assert_eq!(r.after, 2);

        stack.undo();
        stack.push("step 3", 1, 9);
        assert!(!stack.can_redo());
    }
}
