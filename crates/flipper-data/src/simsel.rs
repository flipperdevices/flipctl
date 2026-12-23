//! Which SIM card the modem uses.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Physical,
    Esim,
}

impl Card {
    pub fn name(self) -> &'static str {
        match self {
            Card::Physical => "Physical",
            Card::Esim => "Flipper eSIM",
        }
    }

    pub fn other(self) -> Card {
        match self {
            Card::Physical => Card::Esim,
            Card::Esim => Card::Physical,
        }
    }

    /// The word `flipctl sim-sel` takes and prints.
    pub fn word(self) -> &'static str {
        match self {
            Card::Physical => "physical",
            Card::Esim => "esim",
        }
    }

    pub fn from_word(word: &str) -> Option<Card> {
        [Card::Physical, Card::Esim].into_iter().find(|c| c.word() == word)
    }
}
