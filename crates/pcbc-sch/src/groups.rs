//! Pin groups: the pins joined by wires drawn so far, and whether each group carries its net's name. A union-find
//! with an undo log, so a candidate the layout takes back costs what it changed, not a copy of every group.

use std::collections::BTreeMap;

/// A pin of a sheet symbol: (symbol, pin).
pub type PinKey = (usize, usize);

#[derive(Clone, Debug)]
enum Undo {
    New(PinKey),
    Parent(usize, usize),
    Size(usize, usize),
    Named(usize, bool),
}

#[derive(Clone, Debug, Default)]
pub struct Groups {
    of: BTreeMap<PinKey, usize>,
    parent: Vec<usize>,
    size: Vec<usize>,
    named: Vec<bool>,
    log: Vec<Undo>,
}

impl Groups {
    /// A point in the log: `undo` takes back everything after it.
    pub fn mark(&self) -> usize {
        self.log.len()
    }

    pub fn undo(&mut self, mark: usize) {
        while self.log.len() > mark {
            match self.log.pop() {
                Some(Undo::New(pin)) => {
                    self.of.remove(&pin);
                    self.parent.pop();
                    self.size.pop();
                    self.named.pop();
                }
                Some(Undo::Parent(g, old)) => self.parent[g] = old,
                Some(Undo::Size(g, old)) => self.size[g] = old,
                Some(Undo::Named(g, old)) => self.named[g] = old,
                None => {}
            }
        }
    }

    fn find(&self, g: usize) -> usize {
        let mut r = g;
        while self.parent[r] != r {
            r = self.parent[r];
        }
        r
    }

    /// The group of `pin`, a new one of its own when it has none.
    pub fn group(&mut self, pin: PinKey) -> usize {
        if let Some(&g) = self.of.get(&pin) {
            return self.find(g);
        }
        let g = self.parent.len();
        self.parent.push(g);
        self.size.push(1);
        self.named.push(false);
        self.of.insert(pin, g);
        self.log.push(Undo::New(pin));
        g
    }

    /// Whether `pin` is in a group yet.
    pub fn has(&self, pin: PinKey) -> bool {
        self.of.contains_key(&pin)
    }

    /// Every pin in a group, in order.
    pub fn pins(&self) -> Vec<PinKey> {
        self.of.keys().copied().collect()
    }

    /// Join two pins' groups (the smaller under the larger); the group is named when either was.
    pub fn join(&mut self, a: PinKey, b: PinKey) {
        let (ga, gb) = (self.group(a), self.group(b));
        if ga == gb {
            return;
        }
        let (big, small) = if self.size[ga] >= self.size[gb] { (ga, gb) } else { (gb, ga) };
        self.log.push(Undo::Parent(small, self.parent[small]));
        self.parent[small] = big;
        self.log.push(Undo::Size(big, self.size[big]));
        self.size[big] += self.size[small];
        if self.named[small] && !self.named[big] {
            self.set_named(big);
        }
    }

    pub fn named(&self, g: usize) -> bool {
        self.named[self.find(g)]
    }

    pub fn set_named(&mut self, g: usize) {
        let r = self.find(g);
        if !self.named[r] {
            self.log.push(Undo::Named(r, false));
            self.named[r] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_join_and_a_name_are_taken_back_to_the_mark() {
        let mut g = Groups::default();
        let a = g.group((0, 0));
        g.set_named(a);
        let m = g.mark();
        g.join((0, 0), (1, 1));
        g.join((2, 0), (1, 1));
        assert_eq!(g.group((2, 0)), g.group((0, 0)));
        let r = g.group((2, 0));
        assert!(g.named(r));
        g.undo(m);
        assert!(!g.has((1, 1)) && !g.has((2, 0)));
        let r = g.group((0, 0));
        assert!(g.named(r));
        assert_eq!(g.pins(), vec![(0, 0)]);
    }
}
