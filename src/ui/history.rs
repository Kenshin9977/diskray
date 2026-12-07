//! Dossier affiché et historique précédent / suivant.

#[derive(Default)]
pub struct History {
    /// Dossier affiché dans la treemap.
    pub view: u32,
    back: Vec<u32>,
    fwd: Vec<u32>,
}

impl History {
    pub fn reset(&mut self) {
        *self = History::default();
    }

    /// Va dans `n` ; l'historique « suivant » est perdu.
    pub fn go(&mut self, n: u32) {
        if n != self.view {
            self.back.push(self.view);
            self.fwd.clear();
            self.view = n;
        }
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.fwd.is_empty()
    }

    /// Précédent : le nouveau dossier affiché.
    pub fn back(&mut self) -> Option<u32> {
        Self::step(&mut self.view, &mut self.back, &mut self.fwd)
    }
    pub fn forward(&mut self) -> Option<u32> {
        Self::step(&mut self.view, &mut self.fwd, &mut self.back)
    }

    fn step(view: &mut u32, from: &mut Vec<u32>, to: &mut Vec<u32>) -> Option<u32> {
        let n = from.pop()?;
        to.push(*view);
        *view = n;
        Some(n)
    }

    /// Nouveaux numéros après une mise à jour de l'arbre (`None` : disparu).
    pub fn remap(&mut self, f: &dyn Fn(u32) -> Option<u32>) {
        self.view = f(self.view).unwrap_or(0);
        self.back = self.back.iter().filter_map(|&n| f(n)).collect();
        self.fwd = self.fwd.iter().filter_map(|&n| f(n)).collect();
    }

    /// Oublie les dossiers qui n'existent plus (après une suppression).
    pub fn retain(&mut self, alive: impl Fn(u32) -> bool) {
        self.back.retain(|&n| alive(n));
        self.fwd.retain(|&n| alive(n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward() {
        let mut h = History::default();
        h.go(3);
        h.go(7);
        assert_eq!(h.back(), Some(3));
        assert_eq!(h.back(), Some(0));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some(3));
        h.go(9);
        assert!(!h.can_forward());
        h.retain(|n| n != 3);
        assert_eq!(h.back(), Some(0));
    }
}
