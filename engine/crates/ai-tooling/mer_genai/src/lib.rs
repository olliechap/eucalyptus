//! Review queue for generated source. This crate does not generate meshes, textures, or audio.

#![forbid(unsafe_code)]

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewItem {
    pub id: u64,
    pub label: String,
    pub approved: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct ReviewQueue {
    next: u64,
    items: Vec<ReviewItem>,
}

impl ReviewQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn submit(&mut self, label: impl Into<String>) -> u64 {
        self.next += 1;
        let id = self.next;
        self.items.push(ReviewItem {
            id,
            label: label.into(),
            approved: None,
        });
        id
    }

    pub fn approve(&mut self, id: u64) -> bool {
        self.set(id, true)
    }

    pub fn reject(&mut self, id: u64) -> bool {
        self.set(id, false)
    }

    pub fn pending(&self) -> Vec<&ReviewItem> {
        self.items
            .iter()
            .filter(|item| item.approved.is_none())
            .collect()
    }

    fn set(&mut self, id: u64, approved: bool) -> bool {
        let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
            return false;
        };
        item.approved = Some(approved);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_approves_and_rejects_without_generating() {
        let mut queue = ReviewQueue::new();
        let a = queue.submit("mesh batch");
        let b = queue.submit("texture batch");
        assert_eq!(queue.pending().len(), 2);
        assert!(queue.approve(a));
        assert!(queue.reject(b));
        assert!(queue.pending().is_empty());
        assert!(!queue.approve(99));
    }
}
